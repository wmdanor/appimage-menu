import unittest

from check_version import validate


class VersionPolicy(unittest.TestCase):
    def test_one_manual_step(self):
        for version in ("1.9.10", "1.10.0", "2.0.0"):
            with self.subTest(version=version):
                self.assertEqual(validate("1.9.9", version, [version], ["v1.9.9"]), f"v{version}")

    def test_no_tags_still_requires_a_bump(self):
        with self.assertRaises(ValueError):
            validate("0.1.0", "0.1.0", ["0.1.0"], [])

    def test_invalid_bumps(self):
        for version in ("0.9.0", "1.2.3", "1.2.5", "1.3.1", "1.4.0", "2.1.0", "3.0.0",
                        "1.02.4", "1.2.4-rc.1", "1.2.4+build", "v1.2.4"):
            with self.subTest(version=version), self.assertRaises(ValueError):
                validate("1.2.3", version, [version], [])

    def test_duplicate_or_older_release(self):
        for existing in ("v0.1.1", "v0.2.0"):
            with self.subTest(tag=existing), self.assertRaisesRegex(ValueError, "already present"):
                validate("0.1.0", "0.1.1", ["0.1.1"], [existing])

    def test_lockfile_mismatch(self):
        with self.assertRaisesRegex(ValueError, "Cargo.lock"):
            validate("0.1.0", "0.1.1", ["0.1.0"], [])


if __name__ == "__main__":
    unittest.main()
