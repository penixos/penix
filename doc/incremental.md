# Next: dependencies per value, then incremental evaluation

## Where answer reuse stands

The resident evaluator reuses an answer for a later revision of a flake when
nothing the answer was computed from changed (`doc/phase3.md`, "Answers that
carry over to the next revision"). What an answer was computed from is
recorded **per source**: every local source (a `git+file:` or `path:` flake,
or such an input) is mounted through an accessor that notes each read, and an
answer's dependencies are everything read from that source by anything this
evaluator evaluated, up to the moment the answer was done.

That is sound because values are shared. Two installables of one flake share
thunks: a `let` in `flake.nix`, the module system's `lib`, an attribute set
both import. An answer may use a thunk another answer forced earlier, and the
reads that thunk made happened then, not while this answer was evaluated. The
per-source log contains them anyway.

It is also coarse. One evaluation that reads everything taints every answer
from the same source. A flake whose checks format and lint the whole
repository (`./.` copied into a derivation) records "whole tree used" on its
root, so in a build of the checks and several NixOS systems together, every
system's answer depends on every file, and a commit that touches one host
re-evaluates all of them.

## Dependencies per value

The fix is to know, for each value, which reads it depends on:

- While the evaluator forces a thunk, a **collector** is active (a stack, one
  per evaluation fiber, since evaluation is parallel). Each recorded event
  (file read, `lstat`, directory listing, symlink, metadata use, whole-tree
  use) goes into the innermost collector.
- When the thunk finishes, its collected set is stored for the value it
  became and merged into the enclosing collector.
- When evaluation **uses** a value that was already forced, by looking up a
  variable or selecting an attribute, the value's stored set is merged into
  the current collector. This is what makes sharing safe: an answer inherits
  the dependencies of every shared value it touched, wherever they were first
  computed.
- A value produced inside a collector inherits that collector's set at the
  time: an attribute set created by `import ./x.nix` depends on reading
  `x.nix` even though the set itself is not a thunk.
- An answer's dependencies are the set collected while forcing its value.

Sets are file-level, not expression-level: identifiers of recorded events,
interned, kept as hash-consed sorted sets, so a union is usually a pointer
comparison and sets are shared between the many values that have the same
one.

### The hard parts

- **Where the set lives.** A `Value` is 16 bytes with no spare room, and
  forcing a thunk overwrites it in place. A side table keyed by `Value *`
  costs a hash lookup on every variable access, far too slow on the hot path.
  Candidates: record sets only on thunks created while a recording collector
  is active (values from shared remote inputs never need one); keep the table
  per allocation region; or let environments carry one set for all their
  slots, coarser but cheap. The prototype measures which keeps evaluation
  within a few percent of today.
- **Every way a value is used.** Variable lookup, attribute selection, `with`,
  `inherit`, builtins that look inside values (`attrNames`, `toJSON`,
  `deepSeq`, string coercion) all have to merge the sets of what they touch.
  Missing one is unsound, not slow, so the test is an oracle: for many
  revisions of real flakes, a reused answer must equal a fresh evaluation.
- **Parallel evaluation.** Workers force shared thunks for each other; a
  collector belongs to a fiber, and a thunk a worker finishes carries its set
  to whoever waits on it.
- **Memory.** Evaluators now exit after each large request; sets must not make
  a cold evaluation noticeably bigger.

### What it gives

- **Precise answer reuse.** In the build above, a commit that touches one
  host's files re-evaluates that host and the checks, and reuses the other
  hosts' answers. No change to how flakes are written.
- **The base for incremental evaluation.** With a set on every value, a value
  whose dependencies are unchanged in the next revision is the same value. If
  the evaluator keeps values of a revision, the next revision can take them
  instead of evaluating again: the module system's merged option values,
  `config.systemd.units`, a package set built with a local overlay. A NixOS
  rebuild after an edit would then re-evaluate only what the edited file
  feeds into. That is the step that brings the remaining ~1.6 s of module
  evaluation per system towards zero, and the one deferred until now. It
  needs values to survive across revisions, which conflicts with evaluators
  that exit to save memory: it will keep only what is cheap to keep and
  likely to be reused.

## A cheaper step that may come first

Separate **instances of the root flake per installable**, each mounted at its
own path (lazy-trees-style virtual store paths, or a distinct accessor per
instance), give each answer only the reads of its own instance. Shared remote
inputs stay shared. It costs evaluating the root's own top level once per
installable, and it is exact only where installables share nothing local,
which is the common case for a CI build of checks and hosts. It needs lazy
trees or an equivalent to be proven `.drv`-identical first.

## Order

1. Prototype collectors and per-value sets in the evaluator, behind a setting,
   recording only; measure the overhead on nixpkgs and a large NixOS system.
2. An oracle for reuse: replay a flake's history, compare every reused answer
   with a fresh evaluation.
3. Use the sets for answer reuse; drop the per-source union.
4. Keep values across revisions for the parts that are expensive and stable
   (module system merges, package sets with local overlays), and measure a
   NixOS rebuild after an edit.
