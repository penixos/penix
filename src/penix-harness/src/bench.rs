use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::fixture::NixpkgsInput;
use crate::oracle::write_json;
use crate::run::{self, Measured, Nix};
use crate::stats::{gib, seconds, summarize};
use crate::{Common, fixture};

pub struct Options {
    pub only: Option<Vec<String>>,
    pub runs: Option<usize>,
    pub full: bool,
    pub offline: bool,
    pub substitute: String,
    pub nixpkgs_tarball: Option<(String, String)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    NixosEval,
    NixosEvalCached,
    NixosNoopBuild,
    Develop,
    Search,
    SearchCached,
    FlakeLock,
    FlakeCopy,
    NixpkgsEval,
    Substitute,
}

struct Spec {
    kind: Kind,
    name: &'static str,
    description: &'static str,
    runs: usize,
    full_runs: usize,
    full_only: bool,
    network: bool,
    linux_only: bool,
}

impl Spec {
    const fn new(kind: Kind, name: &'static str, description: &'static str) -> Self {
        Self {
            kind,
            name,
            description,
            runs: 3,
            full_runs: 5,
            full_only: false,
            network: false,
            linux_only: false,
        }
    }

    const fn runs(mut self, runs: usize, full_runs: usize) -> Self {
        self.runs = runs;
        self.full_runs = full_runs;
        self
    }

    const fn full_only(mut self) -> Self {
        self.full_only = true;
        self
    }

    const fn network(mut self) -> Self {
        self.network = true;
        self
    }

    const fn linux_only(mut self) -> Self {
        self.linux_only = true;
        self
    }
}

const LOCK_INPUTS: usize = 32;

const SPECS: &[Spec] = &[
    Spec::new(
        Kind::NixosEval,
        "nixos-eval",
        "evaluate a Hyprland desktop NixOS flake to its .drv, eval cache off",
    ),
    Spec::new(
        Kind::NixosEvalCached,
        "nixos-eval-cached",
        "the same with a warm eval cache",
    ),
    Spec::new(
        Kind::NixosNoopBuild,
        "nixos-noop-build",
        "nix build of the already-built desktop system",
    )
    .linux_only(),
    Spec::new(
        Kind::Develop,
        "develop",
        "nix develop --command true on a primed dev shell",
    ),
    Spec::new(
        Kind::Search,
        "search",
        "nix search over all of nixpkgs, eval cache off",
    )
    .runs(2, 2)
    .full_only(),
    Spec::new(
        Kind::SearchCached,
        "search-cached",
        "nix search over nixpkgs with a warm eval cache",
    )
    .full_only(),
    Spec::new(
        Kind::FlakeLock,
        "flake-lock",
        "lock a flake with 32 local git inputs from an empty cache",
    ),
    Spec::new(
        Kind::FlakeCopy,
        "flake-copy",
        "evaluate one attribute of a flake whose input is a local nixpkgs-sized path",
    )
    .runs(1, 3),
    Spec::new(
        Kind::NixpkgsEval,
        "nixpkgs-eval",
        "evaluate nixpkgs CI attributes to .drv paths (1000, or 5000 with --full)",
    )
    .runs(1, 3),
    Spec::new(
        Kind::Substitute,
        "substitute",
        "download a closure from cache.nixos.org into an empty store",
    )
    .runs(1, 2)
    .network(),
];

pub fn list() {
    for spec in SPECS {
        let mut tags = Vec::new();
        if spec.full_only {
            tags.push("full");
        }
        if spec.network {
            tags.push("network");
        }
        if spec.linux_only {
            tags.push("linux");
        }
        let tags = if tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", tags.join(", "))
        };
        println!("{:<20} {}{tags}", spec.name, spec.description);
    }
}

struct Ctx<'a> {
    common: &'a Common,
    opts: &'a Options,
    root: PathBuf,
    conf: PathBuf,
    host: String,
    fixture: PathBuf,
    copy_fixture: PathBuf,
    lock_inputs: Vec<PathBuf>,
    pre_eval: Option<PathBuf>,
    substitute_path: Option<String>,
}

impl Ctx<'_> {
    fn dir(&self, spec: &Spec, nix: &Nix) -> Result<PathBuf, String> {
        let dir = self.root.join(nix.label).join(spec.name);
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(dir)
    }

    fn warm_cache(&self, nix: &Nix) -> PathBuf {
        self.root.join(nix.label).join("cache")
    }

    fn nix(&self, nix: &Nix, cache: &Path) -> Command {
        nix.command("nix", &self.conf, cache)
    }

    fn toplevel(&self) -> String {
        format!(
            "path:{}#nixosConfigurations.bench.config.system.build.toplevel",
            self.fixture.display()
        )
    }

    fn nixpkgs_chunk(&self) -> usize {
        if self.opts.full { 5000 } else { 1000 }
    }
}

fn select(opts: &Options, host: &str) -> Result<Vec<&'static Spec>, String> {
    if let Some(only) = &opts.only
        && let Some(unknown) = only.iter().find(|n| !SPECS.iter().any(|s| s.name == *n))
    {
        return Err(format!("unknown benchmark '{unknown}' (see --list)"));
    }
    let named = |spec: &Spec| {
        opts.only
            .as_ref()
            .is_some_and(|o| o.iter().any(|n| n == spec.name))
    };
    Ok(SPECS
        .iter()
        .filter(|spec| match &opts.only {
            Some(_) => named(spec),
            None => opts.full || !spec.full_only,
        })
        .filter(|spec| {
            if spec.linux_only && !host.ends_with("-linux") {
                eprintln!("skipping {} (Linux only)", spec.name);
                false
            } else if spec.network && opts.offline {
                eprintln!("skipping {} (--offline)", spec.name);
                false
            } else {
                true
            }
        })
        .collect())
}

pub fn run(common: &Common, opts: &Options) -> Result<bool, String> {
    let host = fixture::host_system();
    let selected = select(opts, &host)?;
    let root = common.out.join("bench");
    fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut ctx = Ctx {
        common,
        opts,
        conf: run::write_conf(&root)?,
        fixture: root.join("fixture"),
        copy_fixture: root.join("copy-fixture"),
        lock_inputs: Vec::new(),
        pre_eval: None,
        substitute_path: None,
        host,
        root,
    };
    prepare(&mut ctx, &selected)?;

    let nixes = common.nixes();
    let mut results = Vec::new();
    for spec in &selected {
        eprintln!("== {}: {}", spec.name, spec.description);
        for nix in nixes {
            setup(&ctx, spec, nix)?;
        }
        let runs = opts
            .runs
            .unwrap_or(if opts.full { spec.full_runs } else { spec.runs });
        let mut measured: [Vec<Measured>; 2] = [Vec::new(), Vec::new()];
        for i in 0..runs {
            for (which, nix) in nixes.iter().enumerate() {
                let dir = ctx.dir(spec, nix)?;
                let mut command = command(&ctx, spec, nix, i)?;
                let m = run::checked(&mut command, &dir, &format!("run-{i}"))?;
                cleanup(&ctx, spec, nix, i)?;
                eprintln!(
                    "  {} run {}/{runs}: {:.3} s, {:.2} GiB",
                    nix.label,
                    i + 1,
                    seconds(m.wall),
                    gib(m.max_rss)
                );
                measured[which].push(m);
            }
        }
        results.push((*spec, measured));
    }

    print_table(&results);
    let report = json!({
        "host": ctx.host,
        "full": opts.full,
        "nixpkgs": common.nixpkgs,
        "reference": common.reference.bin,
        "candidate": common.candidate.bin,
        "benchmarks": results.iter().map(|(spec, [r, c])| json!({
            "name": spec.name,
            "description": spec.description,
            "reference": runs_json(r),
            "candidate": runs_json(c),
        })).collect::<Vec<_>>(),
    });
    let path = common.out.join("bench.json");
    write_json(&path, &report)?;
    eprintln!("bench: results in {}", path.display());
    Ok(true)
}

fn prepare(ctx: &mut Ctx, selected: &[&Spec]) -> Result<(), String> {
    let uses = |kinds: &[Kind]| selected.iter().any(|s| kinds.contains(&s.kind));
    let reference = &ctx.common.reference;
    let logs = ctx.root.join("prepare");
    fs::create_dir_all(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
    let cache = ctx.warm_cache(reference);
    if uses(&[
        Kind::NixosEval,
        Kind::NixosEvalCached,
        Kind::NixosNoopBuild,
        Kind::Develop,
    ]) {
        let linux = if ctx.host.ends_with("-linux") {
            ctx.host.clone()
        } else {
            fixture::linux_system(&ctx.host)
        };
        let input = match &ctx.opts.nixpkgs_tarball {
            Some((url, nar_hash)) => NixpkgsInput::Tarball {
                url: url.clone(),
                nar_hash: nar_hash.clone(),
            },
            None => {
                eprintln!(
                    "warning: no --nixpkgs-url, the fixture uses a path: input, which re-hashes nixpkgs on every evaluation"
                );
                NixpkgsInput::Path(ctx.common.nixpkgs.clone())
            }
        };
        fixture::bench_flake(&ctx.fixture, &input, &ctx.host, &linux)?;
        let mut lock = ctx.nix(reference, &cache);
        lock.args(["flake", "lock"])
            .arg(format!("path:{}", ctx.fixture.display()));
        run::checked(&mut lock, &logs, "fixture-lock")?;
    }
    if uses(&[Kind::FlakeCopy]) {
        fixture::copy_flake(&ctx.copy_fixture, &ctx.common.nixpkgs)?;
        let mut lock = ctx.nix(reference, &cache);
        lock.args(["flake", "lock"])
            .arg(format!("path:{}", ctx.copy_fixture.display()));
        run::checked(&mut lock, &logs, "copy-fixture-lock")?;
    }
    if uses(&[Kind::FlakeLock]) {
        ctx.lock_inputs = fixture::lock_inputs(&ctx.root.join("lock-inputs"), LOCK_INPUTS)?;
    }
    if uses(&[Kind::NixpkgsEval]) {
        let np = &ctx.common.nixpkgs;
        let mut command = reference.command("nix-instantiate", &ctx.conf, &cache);
        command
            .args(["--store", "dummy://", "--eval", "--strict", "--json"])
            .arg(np.join("ci/eval/pre-eval.nix"))
            .args(["-A", "result", "-I"])
            .arg(np)
            .args(["--option", "restrict-eval", "true"])
            .args(["--option", "eval-system", &ctx.host]);
        run::checked(&mut command, &logs, "pre-eval")?;
        ctx.pre_eval = Some(logs.join("pre-eval.out"));
    }
    if uses(&[Kind::Substitute]) {
        let mut command = ctx.nix(reference, &cache);
        command
            .args(["eval", "--raw", "--file"])
            .arg(&ctx.common.nixpkgs)
            .arg(format!("{}.outPath", ctx.opts.substitute));
        run::checked(&mut command, &logs, "substitute-path")?;
        let path = fs::read_to_string(logs.join("substitute-path.out"))
            .map_err(|e| format!("substitute path: {e}"))?;
        ctx.substitute_path = Some(path.trim().to_owned());
    }
    Ok(())
}

fn setup(ctx: &Ctx, spec: &Spec, nix: &Nix) -> Result<(), String> {
    let prime = match spec.kind {
        Kind::NixosEval | Kind::NixosEvalCached => Some(base(ctx, Kind::NixosEvalCached, nix)),
        Kind::NixosNoopBuild | Kind::Develop | Kind::SearchCached => {
            Some(base(ctx, spec.kind, nix))
        }
        Kind::Search => {
            let mut metadata = ctx.nix(nix, &ctx.warm_cache(nix));
            metadata
                .args(["flake", "metadata"])
                .arg(format!("path:{}", ctx.common.nixpkgs.display()));
            Some(metadata)
        }
        Kind::FlakeLock | Kind::FlakeCopy | Kind::NixpkgsEval | Kind::Substitute => None,
    };
    if let Some(mut command) = prime {
        eprintln!("  {} priming", nix.label);
        run::checked(&mut command, &ctx.dir(spec, nix)?, "prime")?;
    }
    Ok(())
}

fn base(ctx: &Ctx, kind: Kind, nix: &Nix) -> Command {
    let mut command = ctx.nix(nix, &ctx.warm_cache(nix));
    match kind {
        Kind::NixosEval => {
            command.args(["path-info", "--derivation", &ctx.toplevel()]);
            command.args(["--option", "eval-cache", "false"]);
        }
        Kind::NixosEvalCached => {
            command.args(["path-info", "--derivation", &ctx.toplevel()]);
        }
        Kind::NixosNoopBuild => {
            command.args(["build", "--no-link", &ctx.toplevel()]);
        }
        Kind::Develop => {
            command
                .arg("develop")
                .arg(format!("path:{}#default", ctx.fixture.display()));
            command.args(["--command", "true"]);
        }
        Kind::Search | Kind::SearchCached => {
            command
                .args(["search", "--json"])
                .arg(format!("path:{}", ctx.common.nixpkgs.display()))
                .arg("^hello$");
            if kind == Kind::Search {
                command.args(["--option", "eval-cache", "false"]);
            }
        }
        Kind::FlakeCopy => {
            command
                .args(["eval", "--raw"])
                .arg(format!("path:{}#version", ctx.copy_fixture.display()));
            command.args(["--option", "eval-cache", "false"]);
        }
        Kind::FlakeLock | Kind::NixpkgsEval | Kind::Substitute => {
            unreachable!("benchmark has no shared base command")
        }
    }
    command
}

fn command(ctx: &Ctx, spec: &Spec, nix: &Nix, i: usize) -> Result<Command, String> {
    let dir = ctx.dir(spec, nix)?;
    match spec.kind {
        Kind::FlakeLock => {
            let top = dir.join("top");
            fixture::lock_top(&top, &ctx.lock_inputs)?;
            let mut command = ctx.nix(nix, &fresh(&dir.join(format!("cache-{i}")))?);
            command
                .args(["flake", "lock"])
                .arg(format!("path:{}", top.display()));
            Ok(command)
        }
        Kind::NixpkgsEval => {
            let np = &ctx.common.nixpkgs;
            let pre_eval = ctx.pre_eval.as_ref().expect("pre-eval prepared");
            let mut command = nix.command("nix-env", &ctx.conf, &ctx.warm_cache(nix));
            command
                .args(["--store", "dummy://", "-f"])
                .arg(np.join("ci/eval/chunk.nix"))
                .args(["--option", "restrict-eval", "true"])
                .args(["--option", "eval-system", &ctx.host])
                .args([
                    "--query",
                    "--available",
                    "--drv-path",
                    "--out-path",
                    "--json",
                ])
                .args(["--arg", "chunkSize", &ctx.nixpkgs_chunk().to_string()])
                .args(["--arg", "myChunk", "0"])
                .arg("--argstr")
                .arg("preEvalFile")
                .arg(pre_eval)
                .args(["--arg", "systems", &format!("[ \"{}\" ]", ctx.host)])
                .args(["--arg", "includeBroken", "false"])
                .args(["--argstr", "extraNixpkgsConfigJson", "{}"])
                .arg("-I")
                .arg(np)
                .arg("-I")
                .arg(pre_eval);
            Ok(command)
        }
        Kind::Substitute => {
            let store = fresh(&dir.join(format!("store-{i}")))?;
            let mut command = ctx.nix(nix, &fresh(&dir.join(format!("cache-{i}")))?);
            command
                .args(["copy", "--from", "https://cache.nixos.org", "--to"])
                .arg(format!("local?root={}", store.display()))
                .arg(
                    ctx.substitute_path
                        .as_deref()
                        .expect("substitute path prepared"),
                );
            Ok(command)
        }
        kind => Ok(base(ctx, kind, nix)),
    }
}

fn cleanup(ctx: &Ctx, spec: &Spec, nix: &Nix, i: usize) -> Result<(), String> {
    let dir = ctx.dir(spec, nix)?;
    match spec.kind {
        Kind::FlakeLock => run::remove_tree(&dir.join(format!("cache-{i}"))),
        Kind::Substitute => {
            run::remove_tree(&dir.join(format!("store-{i}")))?;
            run::remove_tree(&dir.join(format!("cache-{i}")))
        }
        _ => Ok(()),
    }
}

fn fresh(dir: &Path) -> Result<PathBuf, String> {
    run::remove_tree(dir)?;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir.to_owned())
}

fn runs_json(runs: &[Measured]) -> Value {
    let wall: Vec<f64> = runs.iter().map(|m| seconds(m.wall)).collect();
    let s = summarize(&wall);
    json!({
        "wallSeconds": { "min": s.min, "median": s.median, "max": s.max },
        "peakRssBytes": runs.iter().map(|m| m.max_rss).max(),
        "runs": runs.iter().map(|m| json!({
            "wallSeconds": seconds(m.wall),
            "userSeconds": seconds(m.user),
            "systemSeconds": seconds(m.system),
            "maxRssBytes": m.max_rss,
        })).collect::<Vec<_>>(),
    })
}

fn print_table(results: &[(&Spec, [Vec<Measured>; 2])]) {
    println!(
        "{:<20} {:>12} {:>12} {:>8} {:>11} {:>11}",
        "benchmark", "reference", "candidate", "ratio", "ref peak", "cand peak"
    );
    for (spec, [r, c]) in results {
        let median = |runs: &[Measured]| {
            summarize(&runs.iter().map(|m| seconds(m.wall)).collect::<Vec<_>>()).median
        };
        let peak = |runs: &[Measured]| gib(runs.iter().map(|m| m.max_rss).max().unwrap_or(0));
        let (rm, cm) = (median(r), median(c));
        println!(
            "{:<20} {:>10.3} s {:>10.3} s {:>7.2}x {:>7.2} GiB {:>7.2} GiB",
            spec.name,
            rm,
            cm,
            cm / rm,
            peak(r),
            peak(c)
        );
    }
}
