import importlib.util
import pathlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "release_candidate", pathlib.Path(__file__).with_name("release-candidate.py")
)
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class CandidateBoundaries(unittest.TestCase):
    def test_exact_bytes_and_tag(self):
        with tempfile.TemporaryDirectory() as temporary:
            installer = pathlib.Path(temporary) / "Jargon.dmg"
            installer.write_bytes(b"synthetic installer")
            commit = "a" * 40
            manifest = release.candidate("jargon-v0.1.0", commit, "development", [installer])
            self.assertEqual(manifest["source_commit"], commit)
            self.assertEqual(manifest["publication"], "NOT_AUTHORIZED")
            release.verify(manifest, [installer])
            installer.write_bytes(b"tampered installer")
            with self.assertRaisesRegex(ValueError, "hash mismatch"):
                release.verify(manifest, [installer])

    def test_refuses_unbound_source_and_duplicate_artifacts(self):
        with tempfile.TemporaryDirectory() as temporary:
            installer = pathlib.Path(temporary) / "Jargon.dmg"
            installer.write_bytes(b"fixture")
            with self.assertRaises(ValueError):
                release.candidate("latest", "a" * 40, "signed", [installer])
            with self.assertRaises(ValueError):
                release.candidate("jargon-v0.1.0", "short", "signed", [installer])
            with self.assertRaises(ValueError):
                release.candidate("jargon-v0.1.0", "a" * 40, "signed", [installer, installer])

    def test_tag_must_exist_at_reviewed_commit(self):
        with patch.object(release.subprocess, "check_output", return_value="a" * 40 + "\n"):
            self.assertEqual(release.tag_commit("jargon-v0.1.0"), "a" * 40)
        with self.assertRaises(ValueError):
            release.tag_commit("latest")
        with patch.object(
            release.subprocess, "check_output", side_effect=subprocess.CalledProcessError(1, "git")
        ):
            with self.assertRaisesRegex(ValueError, "does not exist"):
                release.tag_commit("jargon-v0.1.0")


if __name__ == "__main__":
    unittest.main()
