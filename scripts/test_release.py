import json
from pathlib import Path
import plistlib
import tempfile
import unittest

import release


class VersionTests(unittest.TestCase):
    def test_accepts_stable_versions(self):
        self.assertEqual(release.version_parts("1.20.3"), (1, 20, 3))

    def test_rejects_prereleases_and_leading_zeros(self):
        for version in ("1.0.0-rc.1", "01.0.0", "1.0"):
            with self.subTest(version=version), self.assertRaises(ValueError):
                release.version_parts(version)

    def test_tag_must_match_the_crate_version(self):
        release.validate_tag("v1.2.3", "1.2.3")
        with self.assertRaises(ValueError):
            release.validate_tag("1.2.3", "1.2.3")


class NightlyTests(unittest.TestCase):
    def test_a_nightly_leads_up_to_the_next_patch(self):
        self.assertEqual(release.nightly_tag("0.7.0", "202611180300"), "v0.7.1-nightly.202611180300")
        for build in ("", "0", "01", "1.2", "abc"):
            with self.subTest(build=build), self.assertRaises(ValueError):
                release.nightly_tag("0.7.0", build)

    def test_tags_build_the_crate_version_or_its_nightly(self):
        self.assertEqual(release.tag_version("v0.7.0", "0.7.0"), "0.7.0")
        self.assertEqual(release.tag_version("v0.7.1-nightly.5", "0.7.0"), "0.7.1-nightly.5")
        for tag in ("v0.7.0-nightly.5", "v0.8.0-nightly.5", "0.7.1-nightly.5", "v0.7.1-nightly.05", "nightly"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release.tag_version(tag, "0.7.0")


class PlistTests(unittest.TestCase):
    def test_writes_version_and_build_number(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "Info.plist"
            release.write_plist(output, "1.2.3", "42")
            metadata = plistlib.loads(output.read_bytes())
        self.assertEqual(metadata["CFBundleShortVersionString"], "1.2.3")
        self.assertEqual(metadata["CFBundleVersion"], "42")
        self.assertEqual(metadata["CFBundleExecutable"], "jellocal")

    def test_a_nightly_shows_the_release_it_leads_up_to(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "Info.plist"
            release.write_plist(output, "1.2.4-nightly.7", "42")
            metadata = plistlib.loads(output.read_bytes())
        self.assertEqual(metadata["CFBundleShortVersionString"], "1.2.4")

    def test_rejects_invalid_build_numbers(self):
        with self.assertRaises(ValueError):
            release.write_plist(Path("unused"), "1.2.3", "0")


class ConfigTests(unittest.TestCase):
    def test_release_please_bumps_the_crate(self):
        release.check_config()


if __name__ == "__main__":
    unittest.main()
