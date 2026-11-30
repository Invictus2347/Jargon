import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location(
    "source_release", pathlib.Path(__file__).with_name("source-release.py")
)
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class ArchiveBoundaries(unittest.TestCase):
    def test_private_and_generated_paths_excluded(self):
        for path in [
            "research/vendor/private.rs",
            "planning/notes.md",
            "JARGON-SPEC.md",
            "AGENTS.md",
            "docs/diagram.png",
            "apps/desktop/target/foo.rs",
            "apps/desktop/eval/runs/rating.json",
            "apps/desktop/.env",
            "apps/desktop/models/model.bin",
            "apps/desktop/history.sqlite",
            "../escape.rs",
        ]:
            self.assertFalse(release.allowed(path), path)

    def test_required_source_and_synthetic_fixture_allowed(self):
        for path in [
            "LICENSE",
            "README.md",
            "CONTRIBUTING.md",
            "SECURITY.md",
            "CODE_OF_CONDUCT.md",
            "docs/architecture.md",
            "docs/design/prompt-compiler.md",
            ".github/workflows/release-candidate.yml",
            "apps/desktop/crates/jargon-compose/src/policy-v5.txt",
            "apps/desktop/eval/vision/images/card.png",
            "brand/forest/menu-bar-template.svg",
            "apps/desktop/Cargo.toml",
            "apps/desktop/Cargo.lock",
            "apps/desktop/eslint.config.js",
        ]:
            self.assertTrue(release.allowed(path), path)

    def test_links_and_unreviewed_binary_rejected(self):
        with self.assertRaises(ValueError):
            release.inspect_blob("apps/desktop/link.rs", "120000", b"/private/file")
        with self.assertRaises(ValueError):
            release.inspect_blob("apps/desktop/capture.png", "100644", b"pixels")

    def test_secret_patterns_fail_without_printing_contents(self):
        for prefix, suffix in [
            (b"AKIA", b"A" * 16),
            (b"ghp_", b"x" * 36),
            (b"sk-proj-", b"a" * 45),
        ]:
            with self.assertRaises(ValueError) as caught:
                release.inspect_blob("apps/desktop/source.rs", "100644", prefix + suffix)
            self.assertNotIn((prefix + suffix).decode(), str(caught.exception))


if __name__ == "__main__":
    unittest.main()
