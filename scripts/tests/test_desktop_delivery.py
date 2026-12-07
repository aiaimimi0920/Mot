"""Guard the artifact boundary without starting any delivery process."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from desktop_delivery_support import check_hashes, extract_verified, records


class DesktopDeliveryTests(unittest.TestCase):
    def setUp(self):
        root = Path(__file__).resolve().parents[2] / "build" / "delivery-unit-tests"
        root.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=root)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()

    def test_archive_cannot_escape_target(self):
        archive = self.root / "bad.zip"
        with zipfile.ZipFile(archive, "w") as stream:
            stream.writestr("../escaped.txt", "must not be written")
        with self.assertRaises(ValueError):
            extract_verified(archive, self.root / "unpacked")
        self.assertFalse((self.root / "escaped.txt").exists())

    def test_hashes_detect_changed_artifact(self):
        artifact = self.root / "program.bin"
        artifact.write_bytes(b"original")
        manifest = {"artifact_sha256": {
            artifact.name: hashlib.sha256(artifact.read_bytes()).hexdigest(),
        }}
        (self.root / "release-manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
        self.assertEqual(len(check_hashes(self.root)), 64)
        artifact.write_bytes(b"tampered")
        with self.assertRaises(ValueError):
            check_hashes(self.root)

    def test_hash_manifest_cannot_read_outside_release(self):
        (self.root / "release-manifest.json").write_text(
            json.dumps({"artifact_sha256": {"../outside": "0" * 64}}), encoding="utf-8",
        )
        with self.assertRaises(ValueError):
            check_hashes(self.root)

    def test_records_select_prefix_and_ignore_unfinished_tail(self):
        log = self.root / "game.log"
        log.write_text('engine started\nEVENT: {"event":"ready"}\nEVENT: {"event":', encoding="utf-8")
        self.assertEqual(records(log, "EVENT: "), [{"event": "ready"}])


if __name__ == "__main__":
    unittest.main()
