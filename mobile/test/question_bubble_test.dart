import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/inbox_screen.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/push.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'inbox_test.dart' show question;
import 'links_test.dart' show FakeCore;
import 'push_test.dart' show FakePush;
import 'secrets_test.dart' show fakeMachine, readFake;

/// A run's blocker question in a computer's Inbox.
Map<String, Object?> runQuestion(
  String id,
  int blocker, {
  String project = 'p1',
  String? card,
  int at = 1,
}) => {
  'id': id,
  'at': at,
  'type': 'answer',
  'kind': 'run',
  'title': 'Step $blocker needs something only you can do',
  'text': 'Which fruit?',
  'read': false,
  'key': 'v2-blocker:$blocker',
  'status': 'open',
  'source': {
    'project': project,
    'plan': 'PLAN.md',
    'run': 'r1',
    'blocker': blocker,
  },
  'form': {
    'type': 'blocker',
    'blocker_id': blocker,
    'kind': 'owner_action',
    'answers': ['done', "here's my answer", 'skip'],
    'card': ?card,
    'chat': true,
  },
};

void main() {
  Future<(FakeCore, FakePush)> open(
    WidgetTester tester,
    List<Map<String, Object?>> items, {
    bool pick = true,
  }) async {
    final core = FakeCore()
      ..projects = [
        {'id': 'p1', 'name': 'phonerun', 'path': '/home/me/phonerun'},
      ]
      ..files = {'PLAN.md': '- [ ] **7. Owner fruit**'};
    core.inboxItems['m1'] = items;
    final secrets = Secrets(MemoryBackend());
    final machines = Machines(secrets, read: readFake);
    await machines.keep(fakeMachine('m1', 'Office Mac'));
    final backend = FakePush();
    final push = Push(backend);
    await tester.pumpWidget(
      JagnarApp(
        coreVersion: '9.9.9',
        account: Account(secrets),
        machines: machines,
        links: core.links(),
        push: push,
      ),
    );
    core.road('m1', 'relay');
    await tester.pump();
    await push.start();
    await tester.pumpAndSettle();
    if (pick) {
      await tester.tap(find.byKey(const Key('machine-m1')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('project-p1')));
      await tester.pumpAndSettle();
    }
    return (core, backend);
  }

  Future<void> tapIn(WidgetTester tester, Key key) async {
    await tester.ensureVisible(find.byKey(key));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(key));
    await tester.pumpAndSettle();
  }

  double bubbleOpacity(WidgetTester tester) => tester
      .widget<AnimatedOpacity>(
        find.ancestor(
          of: find.byKey(const Key('question-bubble')),
          matching: find.byType(AnimatedOpacity),
        ),
      )
      .opacity;

  testWidgets(
    'the run screen shows its project\'s questions in a bubble that opens, collapses and goes away',
    (tester) async {
      final card =
          "I'll give step 5 your answer: \"mango\", and run step 5 again. Confirm?";
      final (core, _) = await open(tester, [
        runQuestion('i4', 4, at: 1),
        runQuestion('i5', 5, at: 2, card: card),
        runQuestion('i9', 9, project: 'p2'),
        question('q1'),
      ]);
      // Only this project's run questions: two.
      expect(find.byKey(const Key('question-bubble')), findsOneWidget);
      expect(bubbleOpacity(tester), 1);
      expect(find.byKey(const Key('question-bubble-count')), findsOneWidget);
      expect(
        tester
            .widget<Text>(find.byKey(const Key('question-bubble-count')))
            .data,
        '2',
      );

      await tapIn(tester, const Key('question-bubble'));
      expect(find.byKey(const Key('question-sheet')), findsOneWidget);
      expect(find.text('Question 1 of 2'), findsOneWidget);
      expect(
        find.text('Step 4 needs something only you can do'),
        findsOneWidget,
      );
      expect(bubbleOpacity(tester), 0, reason: 'the sheet takes its place');

      await tapIn(tester, const Key('question-next'));
      expect(find.text('Question 2 of 2'), findsOneWidget);
      expect(
        find.text('Step 5 needs something only you can do'),
        findsOneWidget,
      );

      // Collapsed: the run is seen again; opened again: the same question, the words still typed.
      await tester.ensureVisible(find.byKey(const Key('inbox-run-words')));
      await tester.enterText(
        find.byKey(const Key('inbox-run-words')),
        'half typed',
      );
      await tapIn(tester, const Key('question-collapse'));
      expect(find.byKey(const Key('question-sheet')), findsNothing);
      expect(bubbleOpacity(tester), 1);
      await tapIn(tester, const Key('question-bubble'));
      expect(find.text('Question 2 of 2'), findsOneWidget);
      expect(find.text('half typed'), findsOneWidget);

      // Confirmed: the sheet says so, then closes; one question is left, so the bubble stays, with no count.
      core.v2Answer = (_) {
        core.inboxItems['m1'] = [
          runQuestion('i4', 4),
          runQuestion('i9', 9, project: 'p2'),
        ];
        return {
          'kind': 'resolved',
          'text': 'Done: your answer for step 5: mango',
        };
      };
      await tapIn(tester, const Key('inbox-run-yes'));
      expect(find.text('Done: your answer for step 5: mango'), findsOneWidget);
      expect(
        find.byType(InboxItemScreen),
        findsNothing,
        reason: 'no page of its own',
      );
      await tester.pump(const Duration(seconds: 2));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('question-sheet')), findsNothing);
      expect(bubbleOpacity(tester), 1);
      expect(find.byKey(const Key('question-bubble-count')), findsNothing);

      // The last one settled: the bubble slides away.
      core.v2Answer = (_) {
        core.inboxItems['m1'] = [runQuestion('i9', 9, project: 'p2')];
        return {'kind': 'applied', 'text': 'Skipped.'};
      };
      await tapIn(tester, const Key('question-bubble'));
      await tapIn(tester, const Key('inbox-run-offered-2'));
      await tester.pump(const Duration(seconds: 2));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('question-sheet')), findsNothing);
      expect(bubbleOpacity(tester), 0);
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets(
    'the bubble\'s icon sits in the middle of the circle and the count on its top-right edge',
    (tester) async {
      await open(tester, [runQuestion('i4', 4), runQuestion('i5', 5, at: 2)]);
      await tester.pumpAndSettle();
      final circle = tester.getRect(find.byKey(const Key('question-bubble')));
      final icon = tester.getRect(
        find.byKey(const Key('question-bubble-icon')),
      );
      expect((icon.center - circle.center).distance, lessThan(0.5));
      final count = tester.getCenter(
        find.byKey(const Key('question-bubble-count')),
      );
      expect(count.dx, greaterThan(circle.center.dx));
      expect(count.dy, lessThan(circle.center.dy));
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets('a new question pulses the bubble once', (tester) async {
    final (core, _) = await open(tester, [runQuestion('i4', 4)]);
    core.inboxChange('m1', runQuestion('i5', 5, at: 2));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 200));
    final scale = tester
        .widget<ScaleTransition>(
          find.ancestor(
            of: find.byKey(const Key('question-bubble')),
            matching: find.byType(ScaleTransition),
          ),
        )
        .scale
        .value;
    expect(scale, greaterThan(1));
    await tester.pumpAndSettle();
    expect(
      tester.widget<Text>(find.byKey(const Key('question-bubble-count'))).data,
      '2',
    );
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets(
    'a tapped push for a run question opens its run screen with the question open',
    (tester) async {
      final (_, backend) = await open(tester, [
        runQuestion('i4', 4),
      ], pick: false);
      backend.tapCtl.add(const PushTap('m1', 'i4'));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('runs-screen')), findsOneWidget);
      expect(find.byKey(const Key('question-sheet')), findsOneWidget);
      expect(
        find.text('Step 4 needs something only you can do'),
        findsOneWidget,
      );
      expect(find.byType(InboxItemScreen), findsNothing);
      await tester.pumpWidget(const SizedBox());
    },
  );
}
