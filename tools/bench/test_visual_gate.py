"""In-memory controls for the palette/Connected-strip gate. No screen capture."""
import unittest

from PIL import Image, ImageDraw
from visual_gate import analyze, connected_band


def fixture(scale=1):
    img = Image.new("RGB", (1080 * scale, 710 * scale), (18, 19, 20))
    draw = ImageDraw.Draw(img)
    draw.rectangle((48*scale, 35*scale, 300*scale, 682*scale), fill=(25, 26, 27))
    draw.rectangle((500*scale, 35*scale, 1040*scale, 64*scale-1), fill=(32, 33, 34))
    return img


class VisualGateControls(unittest.TestCase):
    def test_scaled_palette_and_geometry(self):
        for scale in (1, 2):
            with self.subTest(scale=scale):
                img = fixture(scale)
                self.assertTrue(all(r["status"] == "pass" for r in analyze(img, 1080, 710)["regions"]))
                band = connected_band(img, 1080, 710)
                self.assertEqual((band["status"], band["logical_top"], band["logical_thickness"]),
                                 ("pass", 35.0, 29.0))

    def test_missing_dark_modern_blank_image_is_not_a_pass(self):
        img = Image.new("RGB", (1080, 710), (31,31,31))
        self.assertTrue(all(r["status"] == "mismatch" for r in analyze(img, 1080, 710)["regions"]))
        self.assertEqual(connected_band(img, 1080, 710)["status"], "missing")

    def test_bad_aspect_refused(self):
        with self.assertRaises(ValueError):
            analyze(fixture(), 1080, 810)

    def test_wrong_height_not_corrected_to_expected_height(self):
        img = fixture()
        ImageDraw.Draw(img).rectangle((500, 64, 1040, 85), fill=(32, 33, 34))
        self.assertEqual(connected_band(img, 1080, 710)["status"], "mismatch")


if __name__ == "__main__":
    unittest.main()
