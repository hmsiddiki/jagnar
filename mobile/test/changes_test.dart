import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/changes.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/pictures.dart';
import 'package:jagnar/src/runs.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show FakeCore;
import 'runs_test.dart' show plan;
import 'secrets_test.dart' show fakeMachine, readFake;

const gitDiff = '''diff --git a/lib/a.dart b/lib/a.dart
index 1111111..2222222 100644
--- a/lib/a.dart
+++ b/lib/a.dart
@@ -3,4 +3,5 @@ class A {
 one
-two
+TWO
+two and a half
 three
\\ No newline at end of file
''';

const ownDiff = '''--- README.md (before this step)
+++ README.md (after)
@@ -1,1 +1,2 @@
 # hi
+More words.
''';

/// A 1×1 picture.
const png =
    'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==';

/// A run with its start snapshot; step 1 tried twice, step 2 once.
Map<String, Object?> runView() => {
  'projectId': 'p1',
  'run': {
    'file': 'docs/PLAN.md',
    'status': 'done',
    'snapshot': {
      'id': 'snap1',
      'also': ['vendor/own'],
    },
    'steps': [
      {
        'number': '1',
        'title': 'Shell',
        'status': 'done',
        'changed': ['lib/a.dart'],
        'attempts': [
          {'model': 'm', 'sessionId': 's1a', 'costUsd': 0.1},
          {'model': 'm', 'sessionId': 's1b', 'costUsd': 0.1},
        ],
      },
      {
        'number': '2',
        'title': 'Docs',
        'status': 'done',
        'changed': ['README.md'],
        'attempts': [
          {'model': 'm', 'sessionId': 's2', 'costUsd': 0.1},
        ],
      },
      {'number': '3', 'title': 'Later', 'status': 'waiting', 'attempts': <Object>[]},
    ],
  },
  'running': false,
};

void main() {
  group('diffs', () {
    test('a git diff is read with its heads, hunks and line numbers', () {
      final lines = parseDiff(gitDiff);
      expect(
        [for (final l in lines) l.kind],
        [
          DiffKind.head,
          DiffKind.head,
          DiffKind.head,
          DiffKind.head,
          DiffKind.hunk,
          DiffKind.same,
          DiffKind.del,
          DiffKind.add,
          DiffKind.add,
          DiffKind.same,
          DiffKind.note,
        ],
      );
      expect(lines[5].text, 'one');
      expect((lines[5].oldNo, lines[5].newNo), (3, 3));
      expect((lines[6].text, lines[6].oldNo, lines[6].newNo), ('two', 4, null));
      expect((lines[7].text, lines[7].newNo), ('TWO', 4));
      expect((lines[8].newNo, lines[9].oldNo, lines[9].newNo), (5, 5, 6));
      expect(FileChange('lib/a.dart', 'changed', gitDiff).counts, (2, 1));
    });

    test("Jagnar's own diff and a binary note read too", () {
      final own = parseDiff(ownDiff);
      expect(own.where((l) => l.kind == DiffKind.add).single.text, 'More words.');
      final note = parseDiff('logo.png: binary or too large to show (before: none, after: 120 bytes).');
      expect(note.single.kind, DiffKind.note);
      expect(parseDiff(''), isEmpty);
      final c = parseChanges({
        'changes': [
          {'path': 'a', 'kind': 'added', 'diff': 'x'},
          'junk',
        ],
      });
      expect([for (final f in c) '${f.path} ${f.kind}'], ['a added']);
      expect(parseChanges(null), isEmpty);
    });

    test("a run keeps its snapshot, its steps' sessions and their changed files", () {
      final r = RunState.fromJson(runView());
      expect(r.snapshot, 'snap1');
      expect(r.snapshotAlso, ['vendor/own']);
      expect(r.steps.first.changed, ['lib/a.dart']);
      expect(
        [for (final s in r.sessions) '${s.label}=${s.sessionId}'],
        ['1. Shell, try 1=s1a', '1. Shell, try 2=s1b', '2. Docs=s2'],
      );
      expect(
        RunState.fromJson({
          'run': {'file': 'P.md'},
        }).snapshot,
        isNull,
      );
    });

    test('pictures: their words, times and bytes', () {
      expect(toolText('screen_look'), 'A look at the screen');
      expect(toolText('browser_screenshot'), 'Test browser screenshot');
      final at = DateTime(2026, 12, 7, 14, 5).millisecondsSinceEpoch ~/ 1000;
      expect(pictureTime(at, now: DateTime(2026, 12, 7, 20)), '14:05');
      expect(pictureTime(at, now: DateTime(2026, 12, 8)), '7 Dec 14:05');
      expect(pictureTime(0), '');
      expect(pictureBytes(png), isNotNull);
      expect(pictureBytes('data:text/html;base64,AAAA'), isNull);
      expect(pictureBytes(null), isNull);
    });
  });

  group('Changes and pictures from the Runs tab', () {
    Future<FakeCore> open(WidgetTester tester) async {
      final core = FakeCore()
        ..projects = [
          {'id': 'p1', 'name': 'website', 'path': '/home/me/website'},
        ]
        ..files = {'docs/PLAN.md': plan}
        ..runView = runView()
        ..changes = {
          'changes': [
            {'path': 'lib/a.dart', 'kind': 'changed', 'diff': gitDiff},
            {'path': 'README.md', 'kind': 'added', 'diff': ownDiff},
          ],
          'unseen': <Object>[],
          'after': 'snap2',
        };
      final secrets = Secrets(MemoryBackend());
      final machines = Machines(secrets, read: readFake);
      await machines.keep(fakeMachine('m1', 'Office Mac'));
      await tester.pumpWidget(
        JagnarApp(coreVersion: '9.9.9', account: Account(secrets), machines: machines, links: core.links()),
      );
      core.road('m1', 'relay');
      await tester.pump();
      await tester.tap(find.byKey(const Key('machine-m1')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('project-p1')));
      await tester.pumpAndSettle();
      return core;
    }

    testWidgets("the run's changes: files with their counts, each file's diff alone, the next a tap away", (
      tester,
    ) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('run-changes')));
      await tester.pumpAndSettle();
      final asked = core.sent.where((c) => c.$1 == 'snapshots_changes').single.$2;
      expect(asked, {
        'projectId': 'p1',
        'before': 'snap1',
        'also': ['vendor/own'],
        'git': false,
      });
      expect(find.text('Changes of the run'), findsOneWidget);
      expect(find.text('a.dart'), findsOneWidget);
      expect(find.text('lib · changed'), findsOneWidget);
      expect(find.text('+2 −1', findRichText: true), findsOneWidget);
      expect(find.text('+1 −0', findRichText: true), findsOneWidget);

      await tester.tap(find.byKey(const Key('change-lib/a.dart')));
      await tester.pumpAndSettle();
      expect(find.text('1 of 2 · changed'), findsOneWidget);
      expect(find.text('two and a half'), findsOneWidget);
      expect(find.text('More words.'), findsNothing, reason: 'one file at a time');
      expect(tester.widget<IconButton>(find.byKey(const Key('diff-before'))).onPressed, isNull);

      await tester.tap(find.byKey(const Key('diff-next')));
      await tester.pumpAndSettle();
      expect(find.text('2 of 2 · added'), findsOneWidget);
      expect(find.text('More words.'), findsOneWidget);
      expect(tester.widget<IconButton>(find.byKey(const Key('diff-next'))).onPressed, isNull);

      // Unwrapped, the diff scrolls sideways.
      await tester.tap(find.byKey(const Key('diff-wrap')));
      await tester.pumpAndSettle();
      expect(find.byType(SingleChildScrollView), findsOneWidget);
      expect(find.text('More words.'), findsOneWidget);
    });

    testWidgets("a step's changes are only its own files; an error says why", (tester) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('run-steps')));
      await tester.pumpAndSettle();
      expect(tester.widget<ListTile>(find.byKey(const Key('run-step-3. Later'))).onTap, isNull, reason: 'nothing yet');
      await tester.tap(find.byKey(const Key('run-step-2. Docs')));
      await tester.pumpAndSettle();
      expect(find.text('1 file'), findsOneWidget);
      await tester.tap(find.byKey(const Key('step-changes')));
      await tester.pumpAndSettle();
      expect(find.text('Changes of step 2. Docs'), findsOneWidget);
      expect(find.byKey(const Key('change-README.md')), findsOneWidget);
      expect(find.byKey(const Key('change-lib/a.dart')), findsNothing);

      core.fail['snapshots_changes'] = 'The run start snapshot is gone.';
      await tester.drag(find.byKey(const Key('changes-list')), const Offset(0, 300));
      await tester.pumpAndSettle();
      expect(find.text('The run start snapshot is gone.'), findsOneWidget);
    });

    testWidgets('pictures: the test browser now and the tools\' pictures, newest first; one opens with zoom', (
      tester,
    ) async {
      final core = await open(tester);
      core.pictures['s1a'] = [
        {'n': 0, 'tool': 'screen_look', 'at': 0},
      ];
      core.pictures['s2'] = [
        {'n': 0, 'tool': 'browser_screenshot', 'at': 0},
        {'n': 1, 'tool': 'browser_screenshot', 'at': 0},
      ];
      core.pictureData['s2/1'] = png;
      core.browserShots['s2'] = png;
      await tester.tap(find.byKey(const Key('run-pictures')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('picture-browser-now')), findsOneWidget);
      final order = [
        for (final e in tester.widgetList<ListTile>(
          find.descendant(of: find.byKey(const Key('pictures-list')), matching: find.byType(ListTile)),
        ))
          (e.key! as ValueKey<String>).value,
      ];
      expect(order, ['picture-browser-now', 'picture-s2-1', 'picture-s2-0', 'picture-s1a-0']);
      expect(find.text('1. Shell, try 1'), findsOneWidget);

      await tester.tap(find.byKey(const Key('picture-s2-1')));
      await tester.pumpAndSettle();
      expect(core.sent.last.$1, 'agent_session_picture');
      expect(core.sent.last.$2, {'sessionId': 's2', 'n': 1});
      expect(find.byKey(const Key('picture-image')), findsOneWidget);
      final zoom = tester.widget<InteractiveViewer>(find.byKey(const Key('picture-zoom')));
      expect((zoom.minScale, zoom.maxScale), (1, 8));

      await tester.pageBack();
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('picture-s2-0')));
      await tester.pumpAndSettle();
      expect(find.text('That picture is not in the session any more.'), findsOneWidget);
    });

    testWidgets("a step without pictures says so, and its sheet offers only what it has", (tester) async {
      await open(tester);
      await tester.tap(find.byKey(const Key('run-steps')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('run-step-1. Shell')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('step-pictures')));
      await tester.pumpAndSettle();
      expect(find.text('Pictures of step 1. Shell'), findsOneWidget);
      expect(find.byKey(const Key('pictures-none')), findsOneWidget);
    });
  });
}
