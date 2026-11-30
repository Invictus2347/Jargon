"""Infrastructure fixtures only. No model execution or genuine human rating claims."""

import argparse
import contextlib
import copy
import importlib.util
import io
import json
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("evaluation", Path(__file__).with_name("evaluate.py"))
e = importlib.util.module_from_spec(spec)
spec.loader.exec_module(e)


class EvaluationTests(unittest.TestCase):
    def test_corpus_and_each_setting_have_family_holdouts(self):
        data, freeze, counts = e.corpus()
        self.assertEqual(len(data["cases"]), 304)
        self.assertEqual(freeze["held_out_cases"], 76)
        self.assertGreaterEqual(counts["restraint"], 60)
        matrix = e.matrix(data["cases"])
        for level in e.LEVELS:
            for perspective in e.PERSPECTIVES:
                self.assertEqual(
                    len(
                        {
                            r["family"]
                            for r in matrix
                            if r["level"] == level
                            and r["perspective"] == perspective
                            and r["split"] == "holdout"
                        }
                    ),
                    10,
                )

    def test_wilson_zero_and_finite_zero_failure_interval(self):
        self.assertIsNone(e.wilson(0, 0)["rate"])
        interval = e.wilson(20, 20)
        self.assertLess(interval["ci95"][0], 1)
        self.assertAlmostEqual(e.wilson(5, 10)["rate"], 0.5)

    def test_rating_schema_rejects_missing_human_dimensions(self):
        with self.assertRaises(AssertionError):
            e.ratings_valid({"meaning_preserved": True})

    def fixture_run(self, folder):
        _, freeze, _ = e.corpus()
        job = {
            "job_id": "test-job",
            "case_id": "restraint_good-01",
            "arm": "jargon",
            "level": "low",
            "perspective": "auto",
        }
        output = {
            **job,
            "status": "validated",
            "text": "PARSER FIXTURE ONLY; not a model output",
            "processing_ms": 7,
        }
        run = {
            "schema_version": 1,
            "scope": "unit_fixture_no_model_or_human_evidence",
            "run_id": "unit-fixture",
            "profile_id": "unit-fixture-not-qualified",
            "corpus_sha256": freeze["corpus_sha256"],
            "jobs": [job],
            "outputs": [output],
            "outputs_sha256": e.sha([output]),
        }
        run["manifest_sha256"] = e.sha(run)
        path = folder / "run.json"
        e.save(path, run)
        return path

    def test_blinding_has_no_profile_arm_and_blank_human_ratings(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            run = self.fixture_run(p)
            with contextlib.redirect_stdout(io.StringIO()):
                e.blind_command(argparse.Namespace(run=[run], output=str(p / "forms")))
            form = e.load(p / "forms/rater-A.json")
            text = json.dumps(form)
            self.assertNotIn("unit-fixture-not-qualified", text)
            self.assertNotIn('"arm"', text)
            self.assertFalse(form["human_attestation"])
            self.assertIsNone(form["items"][0]["ratings"]["meaning"])
            with self.assertRaises(AssertionError):
                e.adjudicate_command(
                    argparse.Namespace(
                        key=p / "forms/analyst-key-private.json",
                        rater_a=p / "forms/rater-A.json",
                        rater_b=p / "forms/rater-B.json",
                        decisions=None,
                        output=p / "ratings.json",
                    )
                )

    def test_no_ratings_report_is_unknown_and_denominators_zero(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            run = self.fixture_run(p)
            with contextlib.redirect_stdout(io.StringIO()):
                e.report_command(
                    argparse.Namespace(run=[run], ratings=[], output=str(p / "report.json"))
                )
            report = e.load(p / "report.json")
            self.assertEqual(report["qualification"], "UNKNOWN")
            self.assertEqual(
                report["profiles"]["unit-fixture-not-qualified"]["arms"]["jargon"]["holdout"][
                    "meaning"
                ]["denominator"],
                0,
            )

    def test_duplicate_execution_cells_are_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            run = self.fixture_run(p)
            with self.assertRaisesRegex(AssertionError, "Duplicate execution cells"):
                e.report_command(
                    argparse.Namespace(run=[run, run], ratings=[], output=str(p / "report.json"))
                )

    def test_changed_profile_version_cannot_pool_disjoint_cells(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            first = self.fixture_run(p)
            run = e.load(first)
            run["run_id"] = "other-attempt"
            run["jobs"][0]["perspective"] = "physician"
            run["outputs"][0]["perspective"] = "physician"
            run["versions"] = {"model_file": "changed-model"}
            run["outputs_sha256"] = e.sha(run["outputs"])
            run["manifest_sha256"] = e.sha({k: v for k, v in run.items() if k != "manifest_sha256"})
            second = p / "other.json"
            e.save(second, run)
            with self.assertRaisesRegex(AssertionError, "qualification binding changed"):
                e.report_command(
                    argparse.Namespace(
                        run=[first, second], ratings=[], output=str(p / "report.json")
                    )
                )

    def test_rating_cannot_move_output_to_another_profile(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.fixture_run(p)
            run = e.load(path)
            job = run["jobs"][0]
            ratings = {
                **{k: 4 for k in e.SCORES},
                **{k: False for k in e.BOOLEANS},
                **{k: None for k in e.OPTIONAL},
                "rationale": "Unit fixture only",
                "review_time_ms": None,
                "correction_time_ms": None,
            }
            row = {
                **job,
                "run_id": run["run_id"],
                "run_manifest_sha256": run["manifest_sha256"],
                "profile_id": "forged-profile",
                "output_sha256": e.sha(run["outputs"][0]),
                "ratings": ratings,
                "raters": ["fixture-A", "fixture-B"],
            }
            result = p / "ratings.json"
            e.save(
                result,
                {"pending": [], "run_manifest_hashes": [run["manifest_sha256"]], "resolved": [row]},
            )
            with self.assertRaisesRegex(AssertionError, "Ratings do not match frozen output"):
                e.report_command(
                    argparse.Namespace(run=[path], ratings=[result], output=str(p / "report.json"))
                )

    def test_changed_run_output_is_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.fixture_run(p)
            run = e.load(path)
            run["outputs"][0]["text"] = "changed"
            e.save(path, run)
            with self.assertRaises(AssertionError):
                e.checked_run(path)

    def test_adjudication_requires_review_for_disagreement_and_preserves_blinded_display(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            run = self.fixture_run(p)
            with contextlib.redirect_stdout(io.StringIO()):
                e.blind_command(argparse.Namespace(run=[run], output=str(p / "forms")))
            ratings = {
                **{k: 4 for k in e.SCORES},
                **{k: False for k in e.BOOLEANS},
                **{k: None for k in e.OPTIONAL},
                "rationale": "Unit fixture only",
                "review_time_ms": None,
                "correction_time_ms": None,
            }
            ratings.update(
                meaning_preserved=True, usable_without_material_edit=True, minimal_edit_success=True
            )
            for name in ["A", "B"]:
                form = e.load(p / f"forms/rater-{name}.json")
                form.update(
                    rater_id=f"fixture-{name}",
                    human_attestation=True,
                    independent_rating_attestation=True,
                )
                form["items"][0]["ratings"] = copy.deepcopy(ratings)
                if name == "B":
                    form["items"][0]["ratings"]["meaning"] = 3
                e.save(p / f"forms/rater-{name}.json", form)
            args = argparse.Namespace(
                key=p / "forms/analyst-key-private.json",
                rater_a=p / "forms/rater-A.json",
                rater_b=p / "forms/rater-B.json",
                decisions=None,
                output=p / "ratings.json",
            )
            with contextlib.redirect_stdout(io.StringIO()):
                e.adjudicate_command(args)
            result = e.load(p / "ratings.json")
            self.assertEqual(len(result["pending"]), 1)
            self.assertEqual(result["resolved"], [])
            form = e.load(args.rater_a)
            form["items"][0]["output"] = "tampered"
            e.save(args.rater_a, form)
            with self.assertRaises(AssertionError):
                e.adjudicate_command(args)

    def test_failed_model_output_remains_in_execution_denominator(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.fixture_run(p)
            run = e.load(path)
            run["outputs"][0]["status"] = "validation_rejected"
            run["outputs"][0].pop("text")
            run["outputs_sha256"] = e.sha(run["outputs"])
            run["manifest_sha256"] = e.sha({k: v for k, v in run.items() if k != "manifest_sha256"})
            e.save(path, run)
            with contextlib.redirect_stdout(io.StringIO()):
                e.report_command(
                    argparse.Namespace(run=[path], ratings=[], output=str(p / "report.json"))
                )
            report = e.load(p / "report.json")
            profile = report["profiles"]["unit-fixture-not-qualified"]
            self.assertEqual(
                profile["arms"]["jargon"]["execution"]["failed_or_missing_responses"], 1
            )
            self.assertEqual(report["qualification"], "FAIL")


if __name__ == "__main__":
    unittest.main()
