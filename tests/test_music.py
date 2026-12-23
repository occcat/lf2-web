"""Audio checks use short synthetic PCM fixtures, no speakers or microphone."""
from pathlib import Path
import sys
import tempfile
import unittest
import wave

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from music import silent_tracks


class MusicTests(unittest.TestCase):
    def test_only_silent_tracks_with_audible_counterparts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            kate, vanilla = {}, {}
            for edition, tracks in (("kate", kate), ("vanilla", vanilla)):
                (root / "bgm" / edition).mkdir(parents=True)
                for name in ("quiet", "active", "both", "missing", "damaged"):
                    key = f"bgm/{name}.wma"
                    tracks[key] = f"bgm/{edition}/{name}.mp3"
                    path = root / tracks[key]
                    if edition == "vanilla" and name == "missing":
                        continue
                    if name == "damaged":
                        path.write_bytes(b"invalid")
                        continue
                    # FFmpeg detects the content. Use opposite phases after a silent intro.
                    with wave.open(str(path), "wb") as out:
                        out.setparams((2, 2, 22050, 0, "NONE", "not compressed"))
                        out.writeframes(bytes(65536))
                        if name == "active" or (name == "quiet" and edition == "vanilla"):
                            out.writeframes(b"\x01\x00\xff\xff" * 1200)
            self.assertEqual(silent_tracks(root, kate, vanilla), {
                "bgm/kate/quiet.mp3": "bgm/vanilla/quiet.mp3",
                "bgm/kate/both.mp3": None,
                "bgm/kate/missing.mp3": None,
            })
