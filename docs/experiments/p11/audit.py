"""Independent, fail-closed P11 evidence check. Run under Python 3.8+."""
from collections import defaultdict, Counter
from pathlib import Path
import csv, hashlib, json, sys, runpy
from statistics import median
from functools import lru_cache
from struct import pack
from math import ceil

HERE = Path(__file__).resolve().parent
driver = runpy.run_path(str(HERE.parents[2] / "os/scripts/agent-p11.py"))
sha = driver["sha256_file"]


def require(cond, msg):
    if not cond:
        raise ValueError(msg)


def table(path, rows):
    with path.open("w", newline="") as f:
        w = csv.DictWriter(f, list(rows[0]), lineterminator="\n")
        w.writeheader()
        w.writerows(rows)


@lru_cache(maxsize=None)
def workflow_digest(seed, trial):
    """Rebuild the 16 deterministic results independently of the guest and mask."""
    mask = (1 << 64) - 1
    offset = 0xcbf29ce484222325

    def fnv(data, value=offset):
        for byte in data:
            value = ((value ^ byte) * 0x100000001b3) & mask
        return value

    digest = offset
    for error in range(4):
        file_id = 1 + seed % 50 + error * 60
        content = f"E7:{file_id}:{seed}:payload".encode()
        evidence = pack("<BB6xQQQ", 0xe7, error, file_id, 2, fnv(content))
        for branch in range(1, 5):
            task = 1000 + trial * 100 + error * 10 + branch
            value = task ^ ((seed << 13 | seed >> 51) & mask) ^ fnv(evidence) ^ 0x9e3779b9
            for stage in range(16):
                for _ in range(2000):
                    value = (6364136223846793005 * value + (stage ^ 1)) & mask
            digest = fnv(pack("<QQ", task, value), digest)
    return str(digest)


def check(rows, plan, manifest, checks, fp):
    e, v = plan["experiment"], plan["variant"]
    mask = driver["parse_flags"](plan["collab_flags"])[1]
    require(manifest["source_fingerprint"] == fp and manifest["plan_row"] == plan, "source or plan")
    require(manifest["passed"] and checks["passed"] and checks["end_ok"], "boot failure")
    require(manifest["expected_mask"] == mask and set(checks["actual_masks"]) == {str(mask)}, "mask")
    require(manifest["fs_base_sha256"] == manifest["disk_before_sha256"], "non-pristine disk")
    expected = dict(E1=36 if v=="fair" else 12, E2=66, E3=180,
                    E4=10514 if v=="live" else 10321, E5=883, E6=36, E7=6)
    if e=="SOAK":
        require(rows and int(rows[-1]["elapsed_ms"])>=1800000, "short soak")
        last=-1
        for i,r in enumerate(rows,1):
            require(r["phase"]=="cycle" and int(r["round"])==i and int(r["elapsed_ms"])>last, "cycle gap")
            last=int(r["elapsed_ms"])
            require(all(r[k]=="0" for k in "beats caps plans snapshots subs waits".split())
                    and r["agents"]==r["domains"]=="1" and r["frames"]==rows[0]["frames"], "resource drift")
        expected[e]=len(rows)
    require(len(rows)==expected[e]==checks["sample_count"], "missing rows")
    seen = set()
    update_index = Counter()
    notifications = Counter()
    observed = Counter()
    for r in rows:
        key = tuple(r.get(k) for k in ("case_id","phase","op_id","round","observer_index"))
        require(key not in seen, "duplicate row")
        seen.add(key)
        require(all(r[k]==plan[k] for k in ("seed","block","run_id","experiment","variant")), "sample identity")
        require(r["status"]=="ok" and int(r["hz"])>0, "status or clock")
        if r["elapsed_ticks"]!="NA":
            require(int(r["end_tick"])-int(r["start_tick"])==int(r["elapsed_ticks"])>=0, "elapsed")
        p = r["phase"]
        if p in ("check","counterexample"):
            require(r["errno"]==r["expected_errno"], "wrong errno")
        if p=="sample":
            ticks = [int(r[k+"_ticks"]) for k in ("a","b","ordinary")]
            require(sum(ticks)==int(r["total_ticks"]) and min(ticks)>0, "no CPU progress")
        if p=="limit":
            require(r["files"]=="1025" and r["errno"]=="-28","directory limit")
        if p=="resync":
            require(r["resyncs"]=="1","resync")
        if p=="reply":
            require(r["inherit_prop"]==r["inherit_revoke"],"inheritance balance")
            require(r["valid_reports"]==r["expected_reports"] and r["edges_final"]=="0","reply")
        if p=="branch":
            a,b,d = map(int,(r["pages"],r["branches"],r["dirty_pages"]))
            f0,fw,ff = map(int,(r["frames_initial"],r["frames_written"],r["frames_final"]))
            require(f0==(a if v=="cow" else a*(1+b)) and ff==a and
                    fw==(a+b*d if v=="cow" else a*(1+b)) and r["parent_ok"]==r["child_ok"]=="1","frames")
        if p in ("warm","update","fanout"):
            require(r["full_queries"]==("0" if v=="live" else r["subscribers"]), "full query count")
            if p!="fanout" and v=="live":
                require(r["delta_expected"]==r["delta_actual"], "delta mismatch")
        if p=="update":
            i = update_index[r["case_id"]]
            update_index[r["case_id"]]+=1
            f,ratio,b,seed=map(int,(r["files"],r["hit_ratio"],r["round"],r["seed"]))
            offset=(seed ^ (f*13) ^ (b*29))%100
            hit=bool(ratio and (i+offset)%(100//ratio)==0)
            require(r["target_toggle"]==str(int(hit)), "input permutation")
            require(int(r["write_ticks"])+int(r["read_ticks"])==int(r["elapsed_ticks"]), "timing partition")
            if v=="live" and hit:
                require(int(r["delta_id"])==f,"wrong file")
        if p=="fanout":
            require(r["fail_code"]=="0" and r["resyncs"]=="0","reader failure")
            if r["fanout_mode"]=="same":
                require(int(r["pred_evals"])<=1, "repeated predicate")
        if p=="watermark":
            require(all(r[k]=="0" for k in ("wait_edges","watch_entries","live_plans","live_subs",
                    "snapshot_objects","heartbeats","capabilities","own_shared_pages","own_inherited"))
                    and r["domains"]==r["live_agents"]=="1" and r["path_frames"]=="8"
                    and r["frames_available"]==rows[0]["frames_available"], "recovery drift")
        if p=="heartbeat":
            require(r["plans_after"]==r["subs_after"]==r["beats_after"]=="0","heartbeat cleanup")
        if p=="observer":
            observed[r["case_id"],r["round"]]+=1
        if p=="delivery":
            notifications[r["case_id"],r["round"]]=int(r["hit_subscribers"])
            require(r["noise_wakeups"]=="0","spurious wakeup")
            require(r["target_dropped"]=="0" and r["valid_reports"]==r["hit_subscribers"],"notification")
        if p=="round":
            require(r["digest"]==workflow_digest(int(r["seed"]), int(r["round"])), "business digest")
            require(r["full_queries"]==("0" if int(r["mask"])&4 else "20"), "workflow query count")
            require(r["dbg_acks"]=="20" and r["dbg_detected"]=="4" and r["dbg_attempted"]=="16","workflow stages")
            require(v=="mask"+r["mask"] and r["history_ok"]=="1" and r["valid_reports"]=="4"
                    and r["branch_results"]=="16" and r["wait_edges_final"]=="0"
                    and r["missing"]==r["duplicates"]=="0", "workflow")


    require(all(observed[k]==notifications[k] for k in set(observed)|set(notifications)), "observer count")
    if e=="E4":
        require(len(update_index)==80 and set(update_index.values())=={100}, "incomplete matrix")


def audit(src, dest):
    batch=json.loads((src/"batch.json").read_text())
    fp=batch["source_fingerprint"]
    mode=batch["mode"]
    require(mode in ("pilot","formal","soak"), "unknown batch")
    plan=HERE/("formal.csv" if mode=="formal" else "pilot.csv")
    sources={path:digest for digest,path in (line.split("  ",1) for line in (src/"batch-sources.sha256").read_text().splitlines())}
    require(hashlib.sha256(json.dumps(sources,sort_keys=True).encode()).hexdigest()==fp, "source index")
    require(batch["plan_sha256"]==sha(plan),"plan hash")
    dest.mkdir(parents=True,exist_ok=True)
    info, data, tails, errors = [], [], [], []
    workflows, fanout, negative = [], [], []
    compare = defaultdict(list)
    specs=list(csv.DictReader(plan.open()))
    if mode=="soak":
        specs=[dict(next(x for x in specs if x["experiment"]=="E6"),experiment="SOAK",run_id="soak-01")]
    for spec in specs:
        e,v,b,name=(spec[k] for k in ("experiment","variant","block","run_id"))
        valid=False
        for d in sorted((src/e/name).glob("attempt-*"),key=lambda x:int(x.name.split("-")[1])):
            try:
                m,c=[json.loads((d/f).read_text()) for f in ("manifest.json","checks.json")]
                if not c["passed"]:
                    errors.append(dict(run_id=name,attempt=d.name,reason=str(c.get("errors"))[:250]))
                    continue
                if valid:
                    continue
                require(not m["timed_out"] and c["verify_ok"] and c["begin_lines"]=={"E1":72 if v=="fair" else 24,"E3":3}.get(e,1) and c["verify_lines"]==(3 if e=="E3" else 1),"markers")
                require(sha(d/"serial.log")==m["serial_sha256"], "serial hash")
                rows=list(csv.DictReader((d/"samples.csv").open()))
                check(rows,spec,m,c,fp)
                raw=[driver["parse_kv_line"](line.strip()) for line in (d/"serial.log").read_text(errors="replace").splitlines()
                     if line.strip().startswith("P11_SAMPLE ")]
                require(len(raw)==len(rows) and all(all(k=="_marker" or r.get(k)==x for k,x in q.items())
                    for q,r in zip(raw,rows)), "serial/CSV disagreement")
            except Exception as exc:
                raise RuntimeError(f"{d}: {exc}") from exc
            valid=True
            info.append(dict(run_id=name,attempt=d.name,samples=len(rows),wall_s=m["wall_seconds"],
                    serial_sha256=m["serial_sha256"],samples_sha256=sha(d/"samples.csv"),kernel=m["kernel_sha256"],
                    disk=m["disk_before_sha256"],source=fp,guest=m["guest_binaries_sha256"]["agent_p11"],
                    manifest_sha256=sha(d/"manifest.json"),checks_sha256=sha(d/"checks.json"),
                    started_utc=m["started_at_utc"], finished_utc=m["finished_at_utc"],
                    load1_start=m["host_before"]["loadavg"].split()[0],
                    load1_finish=m["host_after"]["loadavg"].split()[0]))
            if mode=="soak":
                table(dest/"cycles.csv",rows)
                continue
            by=defaultdict(list)
            for r in rows:
                if r["warmup"]=="1":
                    continue
                p=r["phase"]
                case=r["case_id"]
                if p=="round":
                    workflows.append({k:r[k] for k in ("run_id","seed","mask","round","digest","elapsed_ticks",
                        "hz","valid_reports","branch_results","history_ok","interferer_chunks","tool_id_collisions")})
                if p=="fanout":
                    fanout.append({k:r[k] for k in ("run_id","case_id","round","op_id","target_toggle","hits",
                        "deliveries","pred_evals","full_queries","elapsed_ticks","hz")})
                if p=="counterexample":
                    negative.append({k:r[k] for k in ("run_id","case_id","errno","expected_errno")})
                if p=="update":
                    case=case.rsplit("-b",1)[0]
                if p=="round":
                    case="workflow"
                if p in ("reply","branch","round","delivery","update","fanout"):
                    payload=(r["target_toggle"],r.get("present")) if e=="E4" else r["digest"]
                    compare[(e,b,case,r["round"],r["op_id"])].append((r["seed"],payload))
                if p in ("observer","check","counterexample","limit","resync","open","close"):
                    continue
                if p=="sample":
                    a,z,o=[int(r[k+"_ticks"]) for k in ("a","b","ordinary")]
                    w=int(r["weight"])
                    r["jain"]=(a/w+z+o)**2/(3*((a/w)**2+z*z+o*o))
                    for k,x in zip(("a","b","ordinary"),(a,z,o)):
                        r[k+"_pct"]=100*x/(a+z+o)
                metrics = dict(sample="a_pct b_pct ordinary_pct jain max_wait_b_ms",
                   reply="elapsed_ticks inherit_prop inherit_revoke valid_handoffs head_changes interferer_chunks",
                   branch="frames_written elapsed_ticks fork_ticks first_write_ticks all_write_ticks reclaim_ticks",
                   update="elapsed_ticks write_ticks read_ticks full_queries pred_evals",
                   fanout="elapsed_ticks write_ticks observers_wait_ticks deliveries full_queries",
                   delivery="target_candidates target_wakeups target_write_ticks wake_ticks noise_candidates noise_write_ticks",
                   heartbeat="counted max_merged_cycles",watermark="frames_available path_frames domains capabilities",
                   round="elapsed_ticks reclaim_ticks full_queries fork_copy_bytes valid_handoffs peak_frames inherit_prop tool_id_collisions")
                for key in metrics[p].split():
                    x=float(r[key])
                    if key.endswith("_ticks"):
                        key=key[:-6]+"_ms"
                        x*=1000/int(r["hz"])
                    by[case,key].append(x)
            for (case,k),xs in sorted(by.items()):
                data.append(dict(experiment=e,block=b,variant=v,case_id=case,metric=k,n=len(xs),value=median(xs)))
                if e=="E4" and k=="elapsed_ms":
                    ys=sorted(xs)
                    tails.append(dict(run_id=name,case_id=case,n=len(xs),median_ms=median(xs),
                        p95_ms=ys[ceil(.95*len(ys))-1],max_ms=max(ys),over100=sum(x>100 for x in ys)))
        require(valid,"no valid attempt: "+name)
    for k,s in compare.items():
        require(len(set(s))==1 and len(s)==dict(E2=3,E3=2,E4=2,E5=2,E7=8)[k[0]],f"unpaired outputs: {k} {s}")
    table(dest/"verified.csv",info)
    if workflows: table(dest/"workflow_rounds.csv", workflows)
    if fanout: table(dest/"fanout_updates.csv", fanout)
    if negative: table(dest/"reply_checks.csv", negative)
    if data: table(dest/"block_medians.csv",data)
    if tails: table(dest/"tail_by_boot.csv",tails)
    if errors:
        table(dest/"failed_attempts.csv",errors)
    print(batch["mode"],fp,len(info),"verified boots",sum(x["samples"] for x in info),"samples",len(errors),"failed attempts")


if __name__=="__main__":
    audit(*map(Path,sys.argv[1:]))
