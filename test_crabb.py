import unittest
from unittest.mock import patch

import crabb


class CleanTranscriptTests(unittest.TestCase):
    def test_removes_fillers_normalizes_punctuation_and_capitalizes(self):
        raw = "um hello   world , this is a test"
        self.assertEqual(crabb.clean_transcript(raw), "Hello world, this is a test.")

    def test_preserves_paragraph_boundaries(self):
        raw = "first thought\n\nsecond thought!"
        self.assertEqual(crabb.clean_transcript(raw), "First thought.\n\nSecond thought!")

    def test_empty_input_is_empty(self):
        self.assertEqual(crabb.clean_transcript("  \n  "), "")


class ClipboardTests(unittest.TestCase):
    @patch("crabb.sys.platform", "linux")
    def test_clipboard_is_explicitly_windows_only(self):
        with self.assertRaisesRegex(RuntimeError, "Windows only"):
            crabb.copy_to_windows_clipboard("private transcript")


if __name__ == "__main__":
    unittest.main()
