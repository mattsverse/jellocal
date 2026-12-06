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


def sums(version="1.2.3"):
    """A SHA256SUMS listing for a release's assets, digests 0…, 1…, 2…, plus a .deb."""
    names = list(release.tap_assets(version).values()) + [f"jellocal_{version}_amd64.deb"]
    return "".join(f"{str(i) * 64}  {name}\n" for i, name in enumerate(names))


class TapVersionTests(unittest.TestCase):
    def test_only_release_tags_reach_the_tap(self):
        self.assertEqual(release.stable_tag_version("v0.4.0"), "0.4.0")
        for tag in ("0.4.0", "v0.4.1-nightly.202612060300", "nightly"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release.stable_tag_version(tag)


class FormulaTests(unittest.TestCase):
    def test_installs_the_linux_archive_for_the_cpu(self):
        formula = release.render_formula("1.2.3", release.parse_sums(sums()))
        base = "https://github.com/mattsverse/jellocal/releases/download/v1.2.3/"
        self.assertNotIn("universal", formula)
        self.assertIn("depends_on :linux", formula)
        self.assertIn(f'url "{base}jellocal-1.2.3-aarch64-unknown-linux-gnu.tar.gz"\n    sha256 "{"1" * 64}"', formula)
        self.assertIn(f'url "{base}jellocal-1.2.3-x86_64-unknown-linux-gnu.tar.gz"\n    sha256 "{"2" * 64}"', formula)
        self.assertIn('  version "1.2.3"\n', formula)
        self.assertIn('bin.install "jellocal"', formula)

    def test_needs_every_archive_in_the_sums(self):
        with self.assertRaises(ValueError):
            release.render_formula("1.2.3", {})

    def test_rejects_nightlies_and_malformed_sums(self):
        with self.assertRaises(ValueError):
            release.render_formula("1.2.4-nightly.5", release.parse_sums(sums()))
        with self.assertRaises(ValueError):
            release.parse_sums("not a checksum  jellocal.tar.gz\n")

    def test_never_downgrades_the_tap(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "Formula/jellocal.rb"
            release.write_formula(output, "1.10.0", sums("1.10.0"))
            with self.assertRaises(ValueError):
                release.write_formula(output, "1.9.0", sums("1.9.0"))
            release.write_formula(output, "1.10.0", sums("1.10.0"))
            release.write_formula(output, "1.10.1", sums("1.10.1"))
            self.assertIn('  version "1.10.1"\n', output.read_text())


class CaskTests(unittest.TestCase):
    def test_installs_the_universal_dmg(self):
        cask = release.render_cask("1.2.3", release.parse_sums(sums()))
        self.assertIn('  version "1.2.3"\n', cask)
        self.assertIn(f'  sha256 "{"0" * 64}"\n', cask)
        self.assertIn("/releases/download/v#{version}/Jellocal-#{version}-universal.dmg", cask)
        self.assertIn('app "Jellocal.app"', cask)

    def test_needs_the_dmg_in_the_sums(self):
        with self.assertRaises(ValueError):
            release.render_cask("1.2.3", {})

    def test_never_downgrades_the_tap(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "Casks/jellocal.rb"
            release.write_cask(output, "1.10.0", sums("1.10.0"))
            with self.assertRaises(ValueError):
                release.write_cask(output, "1.9.0", sums("1.9.0"))

    def test_quits_and_zaps_by_the_bundle_identifier(self):
        identifier = plistlib.loads((release.ROOT / "assets/macos/Info.plist").read_bytes())["CFBundleIdentifier"]
        cask = release.render_cask("1.2.3", release.parse_sums(sums()))
        self.assertIn(f'uninstall quit: "{identifier}"', cask)
        self.assertIn(f"~/Library/Preferences/{identifier}.plist", cask)


if __name__ == "__main__":
    unittest.main()
