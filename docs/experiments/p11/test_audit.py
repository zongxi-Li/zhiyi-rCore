"""Use a real passing attempt as the parser fixture. Never modify logs."""
from pathlib import Path
import csv, json, sys, unittest
from copy import deepcopy
from audit import check, workflow_digest

attempt = Path(sys.argv.pop(1))


class Evidence(unittest.TestCase):
    def setUp(self):
        self.m = json.loads((attempt / "manifest.json").read_text())
        self.c = json.loads((attempt / "checks.json").read_text())
        with (attempt/"samples.csv").open() as f:
            self.rows = list(csv.DictReader(f))
        self.validate()

    def validate(self):
        check(self.rows,self.m["plan_row"],self.m,self.c,self.m["source_fingerprint"])

    def test_missing(self):
        self.rows.pop()
        with self.assertRaisesRegex(ValueError, "missing rows"):
            self.validate()

    def test_duplicate(self):
        self.rows[-1] = deepcopy(self.rows[0])
        with self.assertRaisesRegex(ValueError, "duplicate row"):
            self.validate()

    def test_mask(self):
        self.c["actual_masks"] = ["-1"]
        with self.assertRaisesRegex(ValueError, "mask"):
            self.validate()

    def test_clock(self):
        self.rows[0]["hz"] = "0"
        with self.assertRaisesRegex(ValueError, "clock"):
            self.validate()

    def test_end(self):
        self.c["end_ok"] = False
        with self.assertRaisesRegex(ValueError, "boot failure"):
            self.validate()


class ExtraEvidence(unittest.TestCase):
    def test_workflow_reference(self):
        self.assertEqual(workflow_digest(20261926, 1), "2119062112251652433")

    def test_soak(self):
        plan=dict(experiment="SOAK", variant="recovery",run_id="soak-01",
                  seed="1",block="0",collab_flags="--no-default-features --features collab-metrics")
        from audit import driver
        mask=driver["parse_flags"](plan["collab_flags"])[1]
        manifest=dict(source_fingerprint="x", plan_row=plan, passed=True, expected_mask=mask,
                      fs_base_sha256="a",disk_before_sha256="a")
        checks=dict(passed=True, end_ok=True, actual_masks=[str(mask)], sample_count=2)
        row=dict(plan,phase="cycle",round="1",elapsed_ms="1000",frames="200",domains="1",
                 agents="1",status="ok",hz="10000000",elapsed_ticks="NA",
                 **dict.fromkeys("beats caps plans snapshots subs waits".split(),"0"))
        def validate(**changes):
            end=dict(row,round="2",elapsed_ms="1800000")
            end.update(changes)
            check([row,end],plan,manifest,checks,"x")
        validate()
        for key,value,error in [("round","3","cycle gap"),("elapsed_ms","1799999","short soak"),
                                ("frames","199","resource drift"),("subs","1","resource drift")]:
            with self.subTest(key=key), self.assertRaisesRegex(ValueError,error):
                validate(**{key:value})


if __name__ == "__main__":
    unittest.main()
