import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from temp import c_to_f


class CToF(unittest.TestCase):
    def test_boiling(self):
        self.assertEqual(c_to_f(100), 212)

    def test_freezing(self):
        self.assertEqual(c_to_f(0), 32)


if __name__ == "__main__":
    unittest.main()
