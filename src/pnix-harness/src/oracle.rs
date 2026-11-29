use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::run::{self, Measured, Nix};
use crate::stats::{gib, seconds};
use crate::{Common, fixture};

pub struct Options {
    pub systems: Vec<String>,
    pub chunk_size: usize,
    pub max_chunks: Option<usize>,
    pub jobs: usize,
    pub nixos: bool,
}

#[derive(Default)]
pub struct Diff {
    pub compared: usize,
    pub mismatched: Vec<(String, Value, Value)>,
    pub only_reference: Vec<String>,
    pub only_candidate: Vec<String>,
}

impl Diff {
    pub fn is_clean(&self) -> bool {
        self.mismatched.is_empty()
            && self.only_reference.is_empty()
            && self.only_candidate.is_empty()
    }

    fn absorb(&mut self, other: Diff) {
        self.compared += other.compared;
        self.mismatched.extend(other.mismatched);
        self.only_reference.extend(other.only_reference);
        self.only_candidate.extend(other.only_candidate);
    }

    fn to_json(&self) -> Value {
        const SHOWN: usize = 200;
        json!({
            "compared": self.compared,
            "mismatched": self.mismatched.len(),
            "onlyReference": self.only_reference.len(),
            "onlyCandidate": self.only_candidate.len(),
            "mismatchExamples": self.mismatched.iter().take(SHOWN)
                .map(|(attr, r, c)| json!({ "attr": attr, "reference": r, "candidate": c }))
                .collect::<Vec<_>>(),
            "onlyReferenceExamples": self.only_reference.iter().take(SHOWN).collect::<Vec<_>>(),
            "onlyCandidateExamples": self.only_candidate.iter().take(SHOWN).collect::<Vec<_>>(),
        })
    }

    fn summary(&self) -> String {
        format!(
            "{} compared, {} mismatched, {} only in reference, {} only in candidate",
            self.compared,
            self.mismatched.len(),
            self.only_reference.len(),
            self.only_candidate.len()
        )
    }
}

pub fn compare(
    reference: &Map<String, Value>,
    candidate: &Map<String, Value>,
    project: impl Fn(&Value) -> Value,
) -> Diff {
    let mut diff = Diff::default();
    for (attr, r) in reference {
        match candidate.get(attr) {
            None => diff.only_reference.push(attr.clone()),
            Some(c) => {
                diff.compared += 1;
                let (r, c) = (project(r), project(c));
                if r != c {
                    diff.mismatched.push((attr.clone(), r, c));
                }
            }
        }
    }
    diff.only_candidate = candidate
        .keys()
        .filter(|attr| !reference.contains_key(*attr))
        .cloned()
        .collect();
    diff
}

pub fn derivation_identity(entry: &Value) -> Value {
    json!({
        "drvPath": entry.get("drvPath").cloned().unwrap_or(Value::Null),
        "outputs": entry.get("outputs").cloned().unwrap_or(Value::Null),
    })
}

pub fn release_systems(nixpkgs: &Path) -> Result<Vec<String>, String> {
    let systems = read_json(&nixpkgs.join("pkgs/top-level/release-supported-systems.json"))?;
    systems
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .ok_or_else(|| "release-supported-systems.json is not a list".into())
}

#[derive(Default)]
struct Totals {
    runs: usize,
    cpu: Duration,
    peak: u64,
}

impl Totals {
    fn add(&mut self, m: &Measured) {
        self.runs += 1;
        self.cpu += m.cpu();
        self.peak = self.peak.max(m.max_rss);
    }

    fn to_json(&self) -> Value {
        json!({ "evaluations": self.runs, "cpuSeconds": seconds(self.cpu), "peakRssBytes": self.peak })
    }

    fn summary(&self) -> String {
        format!(
            "{} evaluations, {:.1} s CPU, peak {:.2} GiB",
            self.runs,
            seconds(self.cpu),
            gib(self.peak)
        )
    }
}

struct Ctx<'a> {
    common: &'a Common,
    conf: PathBuf,
    root: PathBuf,
}

impl Ctx<'_> {
    fn command(&self, nix: &Nix, tool: &str) -> Command {
        let cache = self.root.join("cache").join(nix.label);
        let mut command = nix.command(tool, &self.conf, &cache);
        command.args(["--store", "dummy://"]);
        command
    }

    fn logs(&self, system: &str, nix: &Nix) -> Result<PathBuf, String> {
        let dir = self.root.join(system).join(nix.label);
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(dir)
    }
}

fn both<T: Send>(nixes: [&Nix; 2], f: impl Fn(&Nix) -> T + Sync) -> [T; 2] {
    std::thread::scope(|s| {
        let handles = nixes.map(|nix| {
            let f = &f;
            s.spawn(move || f(nix))
        });
        handles.map(|h| h.join().expect("evaluation thread panicked"))
    })
}

pub fn run(common: &Common, opts: &Options) -> Result<bool, String> {
    let root = common.out.join("oracle");
    fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let ctx = Ctx {
        common,
        conf: run::write_conf(&root)?,
        root,
    };
    let nixos_file = fixture::nixos_modules(&ctx.root.join("nix"))?;
    let started = Instant::now();
    let mut clean = true;
    let mut systems = Map::new();
    for system in &opts.systems {
        eprintln!("== {system}");
        let report = run_system(&ctx, opts, system, opts.nixos.then_some(&nixos_file))?;
        clean &= report["clean"].as_bool().unwrap_or(false);
        systems.insert(system.clone(), report);
    }
    let report = json!({
        "clean": clean,
        "nixpkgs": common.nixpkgs,
        "reference": common.reference.bin,
        "candidate": common.candidate.bin,
        "wallSeconds": seconds(started.elapsed()),
        "systems": systems,
    });
    let path = common.out.join("oracle-report.json");
    write_json(&path, &report)?;
    if clean {
        eprintln!(
            "oracle: every compared .drv is identical ({})",
            path.display()
        );
    } else {
        eprintln!("oracle: DIFFERENCES FOUND, see {}", path.display());
    }
    Ok(clean)
}

fn run_system(
    ctx: &Ctx,
    opts: &Options,
    system: &str,
    nixos_file: Option<&PathBuf>,
) -> Result<Value, String> {
    let nixes = ctx.common.nixes();
    let np = &ctx.common.nixpkgs;
    let mut failures: Vec<Value> = Vec::new();
    let mut totals = [Totals::default(), Totals::default()];

    let pre = both(nixes, |nix| {
        let mut command = ctx.command(nix, "nix-instantiate");
        command
            .args(["--eval", "--strict", "--json"])
            .arg(np.join("ci/eval/pre-eval.nix"))
            .args(["-A", "result", "-I"])
            .arg(np)
            .args(restricted(system));
        let logs = ctx.logs(system, nix)?;
        run::checked(&mut command, &logs, "pre-eval").map(|m| (m, logs.join("pre-eval.out")))
    });
    let mut pre_values = Vec::new();
    for (nix, result) in nixes.iter().zip(pre) {
        match result {
            Ok((m, path)) => {
                totals[pre_values.len()].add(&m);
                pre_values.push((read_json(&path)?, path));
            }
            Err(error) => {
                failures.push(json!({ "stage": "pre-eval", "nix": nix.label, "error": error }))
            }
        }
    }
    let [(reference_pre, pre_file), (candidate_pre, _)] = match <[_; 2]>::try_from(pre_values) {
        Ok(values) => values,
        Err(_) => {
            return Ok(system_report(
                &failures,
                None,
                &Diff::default(),
                None,
                &totals,
            ));
        }
    };
    let pre_diff = (reference_pre != candidate_pre).then(|| {
        let (r, c) = (attr_paths(&reference_pre), attr_paths(&candidate_pre));
        json!({
            "onlyReference": r.difference(&c).take(200).collect::<Vec<_>>(),
            "onlyCandidate": c.difference(&r).take(200).collect::<Vec<_>>(),
            "otherFieldsDiffer": r == c,
        })
    });
    if pre_diff.is_some() {
        eprintln!("  pre-eval results differ");
    }

    let attrs = reference_pre["paths"].as_array().map_or(0, Vec::len);
    let total_chunks = attrs.div_ceil(opts.chunk_size);
    let chunks = opts
        .max_chunks
        .map_or(total_chunks, |m| m.min(total_chunks));
    eprintln!(
        "  {attrs} attribute paths, {chunks} of {total_chunks} chunks of {}, {} jobs",
        opts.chunk_size, opts.jobs
    );
    let jobs: Vec<(usize, usize)> = (0..chunks).flat_map(|c| [(c, 0), (c, 1)]).collect();
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<Measured, String>>>> =
        Mutex::new((0..jobs.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..opts.jobs.max(1) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&(chunk, which)) = jobs.get(i) else {
                        break;
                    };
                    let nix = nixes[which];
                    let result = ctx.logs(system, nix).and_then(|logs| {
                        let mut command =
                            chunk_command(ctx, nix, system, &pre_file, opts.chunk_size, chunk);
                        run::checked(&mut command, &logs, &format!("chunk-{chunk}"))
                    });
                    match &result {
                        Ok(m) => eprintln!(
                            "  chunk {}/{chunks} {}: {:.1} s, {:.2} GiB",
                            chunk + 1,
                            nix.label,
                            seconds(m.wall),
                            gib(m.max_rss)
                        ),
                        Err(_) => eprintln!("  chunk {}/{chunks} {}: FAILED", chunk + 1, nix.label),
                    }
                    results.lock().expect("results lock")[i] = Some(result);
                }
            });
        }
    });

    let mut results = results.into_inner().expect("results lock").into_iter();
    let mut packages = Diff::default();
    for chunk in 0..chunks {
        let pair = [results.next().flatten(), results.next().flatten()];
        let mut ok = [false, false];
        for (which, result) in pair.iter().enumerate() {
            match result {
                Some(Ok(m)) => {
                    totals[which].add(m);
                    ok[which] = true;
                }
                Some(Err(error)) => failures.push(json!({
                    "stage": format!("chunk-{chunk}"),
                    "nix": nixes[which].label,
                    "error": error,
                })),
                None => {}
            }
        }
        if ok == [true, true] {
            let read = |nix: &Nix| -> Result<Map<String, Value>, String> {
                let path = ctx.logs(system, nix)?.join(format!("chunk-{chunk}.out"));
                into_object(read_json(&path)?, &path)
            };
            packages.absorb(compare(
                &read(nixes[0])?,
                &read(nixes[1])?,
                derivation_identity,
            ));
        }
    }
    eprintln!("  packages: {}", packages.summary());

    let nixos = match nixos_file.filter(|_| system.ends_with("-linux")) {
        None => None,
        Some(file) => {
            let evaluated = both(nixes, |nix| {
                let mut command = ctx.command(nix, "nix-instantiate");
                command
                    .args(["--eval", "--strict", "--json"])
                    .arg(file)
                    .arg("--arg")
                    .arg("nixpkgs")
                    .arg(np)
                    .args(["--argstr", "system", system])
                    .args(["--option", "allow-import-from-derivation", "false"]);
                let logs = ctx.logs(system, nix)?;
                let m = run::checked(&mut command, &logs, "nixos")?;
                let path = logs.join("nixos.out");
                Ok::<_, String>((m, into_object(read_json(&path)?, &path)?))
            });
            match evaluated {
                [Ok((rm, r)), Ok((cm, c))] => {
                    totals[0].add(&rm);
                    totals[1].add(&cm);
                    let diff = compare(&r, &c, Value::clone);
                    eprintln!("  nixos: {}", diff.summary());
                    Some(diff)
                }
                [r, c] => {
                    for (nix, result) in nixes.iter().zip([r, c]) {
                        if let Err(error) = result {
                            failures.push(
                                json!({ "stage": "nixos", "nix": nix.label, "error": error }),
                            );
                        }
                    }
                    None
                }
            }
        }
    };

    for (nix, t) in nixes.iter().zip(&totals) {
        eprintln!("  {}: {}", nix.label, t.summary());
    }
    if !failures.is_empty() {
        eprintln!("  {} evaluation failures", failures.len());
    }
    let mut report = system_report(&failures, pre_diff, &packages, nixos.as_ref(), &totals);
    report["chunks"] =
        json!({ "evaluated": chunks, "total": total_chunks, "size": opts.chunk_size });
    Ok(report)
}

fn system_report(
    failures: &[Value],
    pre_diff: Option<Value>,
    packages: &Diff,
    nixos: Option<&Diff>,
    totals: &[Totals; 2],
) -> Value {
    let clean = failures.is_empty()
        && pre_diff.is_none()
        && packages.is_clean()
        && nixos.is_none_or(Diff::is_clean);
    json!({
        "clean": clean,
        "preEvalDifference": pre_diff,
        "packages": packages.to_json(),
        "nixos": nixos.map(Diff::to_json),
        "failures": failures,
        "reference": totals[0].to_json(),
        "candidate": totals[1].to_json(),
    })
}

fn restricted(system: &str) -> [&str; 10] {
    [
        "--option",
        "restrict-eval",
        "true",
        "--option",
        "allow-import-from-derivation",
        "false",
        "--option",
        "eval-system",
        system,
        "--show-trace",
    ]
}

fn chunk_command(
    ctx: &Ctx,
    nix: &Nix,
    system: &str,
    pre_file: &Path,
    chunk_size: usize,
    chunk: usize,
) -> Command {
    let np = &ctx.common.nixpkgs;
    let mut command = ctx.command(nix, "nix-env");
    command
        .arg("-f")
        .arg(np.join("ci/eval/chunk.nix"))
        .args(restricted(system))
        .args([
            "--query",
            "--available",
            "--drv-path",
            "--out-path",
            "--json",
        ])
        .args(["--arg", "chunkSize", &chunk_size.to_string()])
        .args(["--arg", "myChunk", &chunk.to_string()])
        .arg("--argstr")
        .arg("preEvalFile")
        .arg(pre_file)
        .args(["--arg", "systems", &format!("[ \"{system}\" ]")])
        .args(["--arg", "includeBroken", "false"])
        .args(["--argstr", "extraNixpkgsConfigJson", "{}"])
        .arg("-I")
        .arg(np)
        .arg("-I")
        .arg(pre_file);
    command
}

fn attr_paths(pre: &Value) -> BTreeSet<String> {
    pre["paths"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|path| {
            path.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(".")
        })
        .collect()
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn into_object(value: Value, path: &Path) -> Result<Map<String, Value>, String> {
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(format!("{}: expected a JSON object", path.display())),
    }
}

pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{compare, derivation_identity};
    use serde_json::{Map, Value, json};

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn compare_reports_mismatches_and_one_sided_attributes_ignoring_other_fields() {
        let reference = object(json!({
            "same": { "drvPath": "/a.drv", "outputs": { "out": "/a" }, "name": "a-1" },
            "differs": { "drvPath": "/b.drv", "outputs": { "out": "/b" } },
            "gone": { "drvPath": "/c.drv", "outputs": { "out": "/c" } },
        }));
        let candidate = object(json!({
            "same": { "drvPath": "/a.drv", "outputs": { "out": "/a" }, "name": "renamed" },
            "differs": { "drvPath": "/b2.drv", "outputs": { "out": "/b" } },
            "new": { "drvPath": "/d.drv", "outputs": { "out": "/d" } },
        }));
        let diff = compare(&reference, &candidate, derivation_identity);
        assert_eq!(diff.compared, 2);
        assert_eq!(
            diff.mismatched
                .iter()
                .map(|m| m.0.as_str())
                .collect::<Vec<_>>(),
            ["differs"]
        );
        assert_eq!(diff.only_reference, ["gone"]);
        assert_eq!(diff.only_candidate, ["new"]);
        assert!(!diff.is_clean());
        assert!(compare(&reference, &reference, derivation_identity).is_clean());
    }
}
