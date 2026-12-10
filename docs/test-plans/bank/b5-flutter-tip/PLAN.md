# Tip calculator

A small Flutter app that splits a restaurant bill. The folder is empty apart from this plan and a README.

## Steps

- [ ] **1. The app and its logic**
  - Create the Flutter app in this folder (`flutter create --project-name tip_split --platforms=macos,android .`).
  - `lib/tip.dart`: `Split split(double bill, double tipPercent, int people)` gives the tip, the total and the amount
    per person, rounded to 2 decimals; a bill below 0, a tip below 0 or fewer than 1 person throws an ArgumentError.
  - Unit tests in `test/tip_test.dart` (at least 5).
  - Done when: `flutter test test/tip_test.dart` passes

- [ ] **2. The screen**
  - Replace the counter page in `lib/main.dart` with one screen: fields for the bill, the tip (a slider, 0-30 %, 15 %
    at the start) and the number of people; below them the tip, total and per-person amounts, updated as the fields
    change. A bad entry shows a short message under its field instead of the amounts.
  - Widget test in `test/widget_test.dart`: typing a bill of 100 with 2 people shows 57.50 per person.
  - Done when: `flutter test` passes and `flutter analyze` shows no errors
  - Needs: 1
