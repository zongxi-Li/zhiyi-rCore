"""Replay one E4 pair in a separate build tree with three extra timers."""
import csv
import json
from pathlib import Path
import runpy
import shutil
import sys
import tempfile

D = Path(__file__).resolve().parent
ROOT = D.parents[2]
out = Path(sys.argv[1]).resolve()
block = int(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
tree = Path(tempfile.mkdtemp(prefix="p11-e4-", dir="/tmp"))
(out/"build-tree.txt").write_text(str(tree)+"\n")
for name in ("rust-toolchain.toml", "Makefile"):
    shutil.copyfile(ROOT/name, tree/name)
original = runpy.run_path(str(ROOT/"os/scripts/agent-p11.py"))["source_fingerprint"]()
for rel in original["sources_sha256"]:
    (tree/rel).parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT/rel, tree/rel)


for lock in ROOT.glob("*/Cargo.lock"):
    if (tree/lock.parent.name).is_dir():
        shutil.copyfile(lock, tree/lock.relative_to(ROOT))


def patch(name, *changes):
    p = tree/name
    text = p.read_text()
    for old, new in changes:
        if text.count(old) != 1:
            raise ValueError(old)
        text = text.replace(old, new)
    p.write_text(text)


patch("os/src/p11_stats.rs",
      ("if index < G_LIVE_AGENTS {", "if index < G_LIVE_AGENTS || (59..62).contains(&index) {"),
      ("out[G_MAGIC] = MAGIC;", """for i in 59..62 {
        out[i] = COUNTERS[i].load(Relaxed);
    }
    out[G_MAGIC] = MAGIC;"""))
patch("os/src/agent_fs.rs",
      ("        store_row(&self.file, &row)?;", """        let start = crate::timer::get_time();
        store_row(&self.file, &row)?;
        let saved = crate::timer::get_time();
        stats::add(59, (saved - start) as u64);"""),
      ("        Ok(())\n    }\n\n    fn posting(", """        stats::add(60, (crate::timer::get_time() - saved) as u64);
        Ok(())
    }

    fn posting("""),
      ("            live::change(old.as_ref(), row, state.revision);", """            let start = crate::timer::get_time();
            live::change(old.as_ref(), row, state.revision);
            stats::add(61, (crate::timer::get_time() - start) as u64);"""))
patch("user/src/p11.rs",
      ("catalog_revisions={} digest={}", "catalog_revisions={} file_id={} store_ticks={} index_ticks={} publish_ticks={} digest={}"),
      ("            (delta_seq ^ delta_rev.rotate_left", """            id, delta(&snap0, &snap1, 59), delta(&snap0, &snap1, 60), delta(&snap0, &snap1, 61),
            (delta_seq ^ delta_rev.rotate_left"""))
patch("os/scripts/agent-p11.py",
      ('with log_path.open("wb") as log:\n            while True:',
       '''with log_path.open("wb") as log, (attempt_dir/"host.csv").open("w") as host:
            print("offset,monotonic_ns", file=host)
            while True:'''),
      ("                log.write(chunk)", '''                if b"\\n" in chunk:
                    print(len(output)+len(chunk),time.monotonic_ns(),sep=",",file=host)
                log.write(chunk)'''))
api = runpy.run_path(str(tree/"os/scripts/agent-p11.py"))
hashes = {rel:api["sha256_file"](tree/rel) for rel in original["sources_sha256"]}
fp = dict(original, sources_sha256=hashes,
          fingerprint=api["sha256_bytes"](json.dumps(hashes,sort_keys=True).encode()))
(out/"sources.sha256").write_text("".join(f"{v}  {k}\n" for k,v in fp["sources_sha256"].items()))
(out/"base.txt").write_text(original["fingerprint"]+"\n")
rows = [r for r in csv.DictReader((D/"formal.csv").open()) if r["experiment"]=="E4" and int(r["block"])==block]
assert len(rows)==2
for r in rows:
    flags=r["collab_flags"]
    b=api["build_variant"](out/"build",flags,api["parse_flags"](flags)[1],fp)
    result=api["run_one"](r,out,b,fp,1800)
    print(r["run_id"],result["passed"],result["wall_seconds"],flush=True)
    if not result["passed"]:
        sys.exit(1)
