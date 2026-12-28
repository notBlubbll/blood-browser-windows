"""Exercise the upstream workflow with a disposable local remote."""
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from scripts.prepare import git, prepare


class PrepareTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.remote = self.root / "fixture"
        self.source = self.root / "work" / "source"
        self.url = self.remote.as_uri()
        git(self.root, "init", "-q", "-b", "main", "fixture")
        git(self.remote, "config", "user.email", "test@example.com")
        git(self.remote, "config", "user.name", "Test")
        git(self.remote, "config", "commit.gpgsign", "false")
        self.first = self.commit("first")
        patches = self.root / "patches"
        patches.mkdir()
        self.patch = patches / "0001-change.patch"
        self.patch.write_bytes(b"--- a/page\n+++ b/page\n@@ -1 +1 @@\n-upstream\n+windows\n")

    def commit(self, label):
        (self.remote / "page").write_bytes(b"upstream\n")
        (self.remote / "version").write_bytes(label.encode())
        git(self.remote, "add", ".")
        git(self.remote, "commit", "-qm", label)
        return git(self.remote, "rev-parse", "HEAD")

    def test_float_and_pin(self):
        self.assertEqual(prepare(self.root, url=self.url), self.first)
        second = self.commit("second")
        self.assertEqual(prepare(self.root, url=self.url), second)
        self.assertEqual((self.source / "version").read_text(), "second")
        self.assertEqual(prepare(self.root, self.first, self.url), self.first)
        self.assertEqual((self.source / "page").read_text(), "windows\n")
        self.assertEqual((self.root / "upstream" / "page").read_text(), "upstream\n")

    def test_conflict_and_local_changes(self):
        prepare(self.root, url=self.url)
        self.patch.write_bytes(self.patch.read_bytes().replace(b"-upstream", b"-missing"))
        with self.assertRaises(subprocess.CalledProcessError):
            prepare(self.root, url=self.url)
        self.assertEqual((self.source / "page").read_text(), "windows\n")
        self.assertFalse((self.root / "work" / "candidate").exists())
        (self.source / "page").write_bytes(b"local\n")
        with self.assertRaises(ValueError):
            prepare(self.root, url=self.url)
        git(self.source, "add", "page")
        with self.assertRaises(ValueError):
            prepare(self.root, url=self.url)
        self.assertEqual((self.source / "page").read_text(), "local\n")
