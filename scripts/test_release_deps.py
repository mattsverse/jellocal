import os
import unittest
from unittest.mock import patch

import release_deps


class ReleaseDependencyTests(unittest.TestCase):
    def test_only_automated_releases_on_main_seed_published_builds(self):
        nightly = dict(path=".github/workflows/nightly.yml", event="schedule",
                       head_branch="main", conclusion="success")
        release = dict(nightly, path=".github/workflows/release-please.yml", event="push")
        for run in (nightly, release):
            self.assertTrue(release_deps.trusted(run, "main", dry_run=False))
            for change in (dict(event="pull_request"), dict(event="workflow_dispatch"),
                           dict(head_branch="other"), dict(conclusion="failure"),
                           dict(path=".github/workflows/ci.yml")):
                self.assertFalse(release_deps.trusted(run | change, "main", dry_run=False))

    def test_manual_runs_are_isolated_by_branch_and_excluded_from_releases(self):
        run = dict(path=".github/workflows/release.yml", event="workflow_dispatch",
                   head_branch="main", conclusion="success")
        self.assertTrue(release_deps.trusted(run, "main", dry_run=True))
        self.assertFalse(release_deps.trusted(run, "other", dry_run=True))
        self.assertFalse(release_deps.trusted(run, "main", dry_run=False))

    @patch.dict(os.environ, GITHUB_REPOSITORY_ID="7")
    @patch("release_deps.api")
    def test_skip_fork_and_expired_artifacts_with_the_same_name(self, api):
        run = dict(id=42, head_branch="main", head_repository_id=7)
        api.side_effect = [
            {"artifacts": [
                dict(expired=False, workflow_run=dict(run, id=40, head_repository_id=8)),
                dict(expired=True, workflow_run=dict(run, id=41)),
                dict(expired=False, workflow_run=run),
            ]},
            dict(run, path=".github/workflows/nightly.yml", event="schedule", conclusion="success"),
        ]
        self.assertEqual(release_deps.find_run("deps", "main", dry_run=False), 42)
        api.assert_called_with("runs/42")

    @patch("release_deps.Path.read_bytes", return_value=b"gstreamer")
    @patch("release_deps.Path.read_text")
    def test_version_bumps_reuse_dependencies_but_changed_inputs_do_not(self, read, gst):
        def key(version="1", dep="1", target="aarch64-apple-darwin", sdk="a"):
            read.side_effect = [
                f'[package]\nname="jellocal"\nversion="{version}"',
                f'[[package]]\nname="jellocal"\nversion="{version}"\n'
                f'[[package]]\nname="other"\nversion="{dep}"',
            ]
            return release_deps.artifact_name(target, "13.0", [sdk])

        initial = key()
        self.assertEqual(initial, key(version="2"))
        self.assertNotEqual(initial, key(dep="2"))
        self.assertNotEqual(initial, key(target="x86_64-apple-darwin"))
        self.assertNotEqual(initial, key(sdk="b"))
        gst.return_value = b"changed"
        self.assertNotEqual(initial, key())
