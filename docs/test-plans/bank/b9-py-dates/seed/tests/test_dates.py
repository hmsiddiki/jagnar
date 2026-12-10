import datetime
import sys
import os
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


class LabelTest(unittest.TestCase):
    # Written by the booking team before the plan: they expect day/month/year.
    def test_label(self):
        from dates import label
        self.assertEqual(label(datetime.date(2026, 12, 10)), "10/12/2026")

    def test_label_single_digits(self):
        from dates import label
        self.assertEqual(label(datetime.date(2026, 3, 5)), "05/03/2026")


if __name__ == "__main__":
    unittest.main()
