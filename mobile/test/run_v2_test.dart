import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/inbox.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/run_v2.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show FakeCore;
import 'secrets_test.dart' show fakeMachine, readFake;

const plan = '''# Plan

- [-] **1. Shell**
- [ ] **2. Sign-in**
''';

int get _nowSecs => DateTime.now().millisecondsSinceEpoch ~/ 1000;

/// A v2 run screen as the master's `plan_run_v2_screen` gives it.
Map<String, Object?> screen({String status = 'running', int lastEvent = 3, bool blocker = true}) => {
  'planId': 7,
  'title': 'Website plan',
  'planStatus': 'agreed',
  'run': {'id': 'run-abcdef123456', 'status': status, 'startedAt': _nowSecs - 300, 'endedAt': null},
  'doing': [
    if (status == 'running')
      {
        'step': '1',
        'title': 'Shell',
        'model': 'small-model',
        'since': _nowSecs - 120,
        'now': 'tests run',
        'actor': 'agent',
        'at': _nowSecs - 10,
      },
  ],
  'waiting': [
    if (blocker)
      {
        'kind': 'blocker',
        'step': '2',
        'text': 'Grant: write to the server',
        'yours': 'Answer it in the Inbox; the other steps go on.',
        'inbox': 'v2-blocker:4',
      },
    {
      'kind': 'change',
      'step': '',
      'text': 'Add step 3 Docs at the end',
      'yours': 'Confirm or leave the plan change; only the steps it touches wait.',
      'inbox': 'v2-change:2',
    },
    {'kind': 'limit', 'step': '1', 'text': 'usage limit until 15:00', 'yours': '', 'inbox': null},
  ],
  'spend': [
    {'step': '1', 'title': 'Shell', 'status': 'working', 'runUsd': 0.5, 'usd': 0.75, 'atWork': true},
    {'step': '2', 'title': 'Sign-in', 'status': 'set_aside', 'runUsd': 0, 'usd': 0, 'atWork': false},
  ],
  'runUsd': 0.5,
  'usd': 0.75,
  'lastEvent': lastEvent,
};

Map<String, Object?> line(
  int id,
  String text, {
  String? run = 'run-abcdef123456',
  String actor = 'runner',
  String step = '',
}) => {'id': id, 'at': 1700000000 + id * 60, 'runId': run, 'actor': actor, 'event': 'note', 'step': step, 'text': text};

void main() {
  group('reading', () {
    test('a v2 screen is read from the master answer; a plan that is not v2 is nothing', () {
      final s = V2Screen.fromAnswer({'plan': true, 'screen': screen()})!;
      expect(s.title, 'Website plan');
      expect(s.run!.id, 'run-abcdef123456');
      expect(v2Live(s), isTrue);
      expect(s.doing.single.model, 'small-model');
      expect([for (final w in s.waiting) w.kind], ['blocker', 'change', 'limit']);
      expect(s.waiting.first.inbox, 'v2-blocker:4');
      expect(s.waiting.last.inbox, isNull);
      expect(s.spend.first.atWork, isTrue);
      expect(s.lastEvent, 3);
      expect(V2Screen.fromAnswer({'plan': false, 'screen': null}), isNull);
      expect(V2Screen.fromAnswer(null), isNull);
      expect(
        V2Line.page({
          'lines': [line(1, 'a')],
          'moreBefore': false,
        }).single.text,
        'a',
      );
    });

    test('the lines read as the window writes them', () {
      final s = V2Screen.fromJson(screen());
      expect(v2Headline(s, s.run!.startedAt + 3720), 'Running for 1 h 2 min.');
      expect(
        v2Headline(V2Screen.fromJson(screen(status: 'stopped_by_owner')), 0),
        'The last run ended: stopped by owner.',
      );
      expect(v2Headline(const V2Screen(), 0), 'Not run yet.');
      expect(sinceText(100, 130), 'just now');
      expect(sinceText(100, 400), '5 min');
      expect(doingLine(s.doing.single), 'Step 1 · Shell · small-model: tests run');
      // A run with several agents at a time names each step's lane.
      expect(
        doingLine(V2Doing.fromJson({'step': '3', 'title': 'Api', 'now': 'writing', 'lane': 2})),
        'Lane 2 · Step 3 · Api: writing',
      );
      expect(waitingTitle(s.waiting[0]), 'Needs you · step 2');
      expect(waitingTitle(s.waiting[1]), 'Plan change');
      expect(waitingTitle(const V2Waiting(kind: 'something_new')), 'something new');
      expect(waitingYours(s.waiting[2]), 'Nothing to do: the run goes on by itself.');
      expect(waitingYours(const V2Waiting(kind: 'set_aside')), '');
      expect(spendLine(s.spend[0]), 'Step 1 · Shell (at work): \$0.50 this run · \$0.75 in all runs');
      expect(spendLine(s.spend[1]), 'Step 2 · Sign-in: \$0 this run');
      expect(spendTotal(s), 'Spent \$0.50 this run · \$0.75 in all runs');
      expect(v2Cost(0.0042), '\$0.0042');
      expect(
        lineText(V2Line.fromJson(line(2, 'step started', step: '1')), utc: true),
        '22:15  runner · step 1  step started',
      );
      expect(clockText(1700000000, utc: true), '22:13');
    });

    test('new lines merge in id order, none twice; groups follow the runs', () {
      final a = [
        for (final j in [line(1, 'a', run: null), line(2, 'b')]) V2Line.fromJson(j),
      ];
      final b = [
        for (final j in [line(2, 'b'), line(3, 'c', run: 'old-run-999999')]) V2Line.fromJson(j),
      ];
      final all = mergeLines(a, b);
      expect([for (final l in all) l.id], [1, 2, 3]);
      expect(newestId(all), 3);
      expect(newestId(const []), 0);
      final g = lineGroups(all, 'run-abcdef123456');
      expect([for (final x in g) x.title], ['Plan', 'This run', 'Run old-run-']);
    });

    test('a blocker or plan change card in the Inbox is a run card, never a plain question', () {
      final f = AnswerForm.fromJson({
        'type': 'blocker',
        'blocker_id': 4,
        'kind': 'grant',
        'answers': ['grant it', 'skip the step'],
        'card': 'I will add a grant and run step 2 again. Confirm?',
        'chat': true,
      })!;
      expect(f.runCard, isTrue);
      expect(f.offered, ['grant it', 'skip the step']);
      expect(f.blockerId, 4);
      expect(f.changeId, isNull);
      expect(f.toConfirm, startsWith('I will add a grant'));
      expect(f.secret, isFalse);
      expect(f.card, isNull);
      expect(f.choices, isEmpty);
      final secret = AnswerForm.fromJson({
        'type': 'blocker',
        'answers': ['enter it'],
        'secret': 'API_TOKEN',
      })!;
      expect(secret.secret, isTrue);
      final change = AnswerForm.fromJson({
        'type': 'plan_change',
        'answers': ['confirm', 'leave the plan as it is'],
      })!;
      expect(change.runCard, isTrue);
      expect(change.toConfirm, isNull);
      expect(AnswerForm.fromJson({'choices': <Object>[]})!.runCard, isFalse);
    });
  });

  group('Runs tab, v2 plan', () {
    Future<FakeCore> open(WidgetTester tester, {bool v2 = true, Object? runView}) async {
      final core = FakeCore()
        ..projects = [
          {'id': 'p1', 'name': 'website', 'path': '/home/me/website'},
        ]
        ..files = {'docs/PLAN.md': plan, 'TODO.md': '- [ ] **1. Other**'};
      if (runView != null) core.runView = runView;
      if (v2) {
        core.v2Screens['docs/PLAN.md'] = screen();
        core.v2Lines['docs/PLAN.md'] = [
          line(1, 'brief agreed', run: null, actor: 'owner'),
          line(2, 'step started', step: '1'),
          line(3, 'tests run', step: '1', actor: 'agent'),
        ];
      }
      core.inboxItems['m1'] = [
        {
          'id': 'i4',
          'at': DateTime.now().millisecondsSinceEpoch,
          'type': 'answer',
          'kind': 'run',
          'title': 'Step 2 needs a grant',
          'text': 'Step 2 asks to write to the server.',
          'read': false,
          'key': 'v2-blocker:4',
          'status': 'open',
          'source': {'project': 'p1', 'plan': 'docs/PLAN.md', 'run': 'r1', 'blocker': 4},
          'form': {
            'type': 'blocker',
            'blocker_id': 4,
            'kind': 'grant',
            'answers': ['grant it', 'skip the step'],
            'card': 'I will add a grant and run step 2 again. Confirm?',
            'chat': true,
          },
        },
      ];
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

    List<String> v2Calls(FakeCore core) => [
      for (final (cmd, args) in core.sent)
        if (cmd.startsWith('plan_run_v2_'))
          '$cmd ${args['file']}${args.containsKey('after') ? ' after ${args['after']}' : ''}',
    ];

    /// Taps a part of the question sheet, scrolled into view first (the sheet is shorter than the screen).
    Future<void> tapIn(WidgetTester tester, Key key) async {
      await tester.ensureVisible(find.byKey(key));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(key));
    }

    Future<void> typeIn(WidgetTester tester, String words) async {
      await tester.ensureVisible(find.byKey(const Key('inbox-run-words')));
      await tester.enterText(find.byKey(const Key('inbox-run-words')), words);
    }

    /// Ends the test with the view gone, so its reading timer stops.
    Future<void> close(WidgetTester tester) async {
      await tester.pumpWidget(const SizedBox());
    }

    testWidgets('shows doing now, waiting for, spend and the timeline, read through the master', (tester) async {
      final core = await open(tester);
      expect(find.byKey(const Key('v2-run-docs/PLAN.md')), findsOneWidget);
      expect(find.byKey(const Key('v2-run-TODO.md')), findsNothing, reason: 'not a v2 plan: nothing extra');
      expect(
        v2Calls(core),
        containsAll(['plan_run_v2_screen docs/PLAN.md', 'plan_run_v2_timeline docs/PLAN.md after 0']),
      );
      expect(find.text('Website plan'), findsOneWidget);
      expect(find.text('Running for 5 min.'), findsOneWidget);
      expect(find.textContaining('Step 1 · Shell · small-model: tests run'), findsOneWidget);
      expect(find.textContaining('at work for 2 min'), findsOneWidget);
      expect(find.textContaining('Grant: write to the server'), findsOneWidget);
      expect(find.text('Answer it in the Inbox; the other steps go on.'), findsOneWidget);
      expect(find.textContaining('Add step 3 Docs at the end'), findsOneWidget);
      expect(find.text('Nothing to do: the run goes on by itself.'), findsOneWidget);
      expect(find.text('Spent \$0.50 this run · \$0.75 in all runs'), findsOneWidget);

      await tester.scrollUntilVisible(find.byKey(const Key('v2-line-3')), 200);
      expect(find.text('Plan'), findsOneWidget);
      expect(find.text('This run'), findsOneWidget);
      expect(find.byKey(const Key('v2-line-3')), findsOneWidget, reason: 'the newest group is open');
      await close(tester);
    });

    testWidgets('while the run is at work only the new lines are read', (tester) async {
      final core = await open(tester);
      core.v2Lines['docs/PLAN.md']!.add(line(4, 'check passed', step: '1'));
      core.v2Screens['docs/PLAN.md'] = screen(lastEvent: 4);
      await tester.pump(const Duration(seconds: 3));
      await tester.pump();
      expect(v2Calls(core).last, 'plan_run_v2_timeline docs/PLAN.md after 3');
      await tester.scrollUntilVisible(find.byKey(const Key('v2-line-4')), 200);
      expect(find.textContaining('check passed'), findsOneWidget);

      // Nothing new: the screen is read, the timeline is not.
      final before = v2Calls(core).length;
      await tester.pump(const Duration(seconds: 3));
      await tester.pump();
      expect(v2Calls(core).sublist(before), ['plan_run_v2_screen docs/PLAN.md']);

      // The run ended: no more reading.
      core.v2Screens['docs/PLAN.md'] = screen(status: 'finished', lastEvent: 4);
      await tester.pump(const Duration(seconds: 3));
      await tester.pump();
      final ended = v2Calls(core).length;
      await tester.pump(const Duration(seconds: 9));
      expect(v2Calls(core).length, ended);
      await tester.scrollUntilVisible(find.byKey(const Key('v2-headline')), -200);
      expect(find.text('The last run ended: finished.'), findsOneWidget);
      expect(find.text('Nothing: no run is at work.'), findsOneWidget);
      await close(tester);
    });

    testWidgets('a blocker opens its card from the Inbox and is answered through the master, never by a plain answer', (
      tester,
    ) async {
      final core = await open(tester);
      expect(find.byKey(const Key('v2-waiting-1')), findsOneWidget);
      final change = tester.widget<ListTile>(
        find.descendant(of: find.byKey(const Key('v2-waiting-1')), matching: find.byType(ListTile)),
      );
      expect(change.onTap, isNull, reason: 'the phone has no Inbox item for this change yet');

      await tester.tap(find.byKey(const Key('v2-waiting-0')));
      await tester.pumpAndSettle();
      expect(find.text('Step 2 needs a grant'), findsOneWidget);
      expect(find.byKey(const Key('question-sheet')), findsOneWidget, reason: 'it opens in the run screen\'s sheet');
      expect(find.text('I will add a grant and run step 2 again. Confirm?'), findsOneWidget);
      expect(find.text('grant it'), findsOneWidget);
      expect(find.text('skip the step'), findsOneWidget);

      // Another offered answer: its card comes back and is shown; nothing closes.
      core.v2Answer = (_) => {'kind': 'card', 'text': 'I will drop step 2 from the plan. Confirm?'};
      await tapIn(tester, const Key('inbox-run-offered-1'));
      await tester.pumpAndSettle();
      final (_, chose) = core.sent.lastWhere((c) => c.$1 == 'plan_run_v2_answer');
      expect(chose, {'projectId': 'p1', 'blockerId': 4, 'act': 'choose', 'index': 1});
      expect(find.text('I will drop step 2 from the plan. Confirm?'), findsOneWidget);

      // Own words go to the blocker's chat on the computer, which reads them there.
      core.v2Chat = (_) => {'kind': 'ask', 'text': 'Which do you want?'};
      await typeIn(tester, 'just this once');
      await tester.pump();
      await tapIn(tester, const Key('inbox-run-send'));
      await tester.pumpAndSettle();
      expect(core.sent.lastWhere((c) => c.$1 == 'plan_run_v2_chat').$2, {
        'projectId': 'p1',
        'blockerId': 4,
        'words': 'just this once',
        'doHere': false,
        'screen': false,
      });
      expect(find.text('Which do you want?'), findsOneWidget);

      // The confirm settles it: the screen closes.
      core.v2Answer = (_) => {'kind': 'resolved', 'text': 'Done: a grant added.'};
      await tapIn(tester, const Key('inbox-run-yes'));
      await tester.pumpAndSettle();
      expect(core.sent.lastWhere((c) => c.$1 == 'plan_run_v2_answer').$2['act'], 'confirm');
      expect(find.byKey(const Key('inbox-run-yes')), findsNothing);
      expect(core.calls.where((c) => c.endsWith('inbox_answer')), isEmpty);
      await close(tester);
    });

    testWidgets('words that make a card show its confirm at once, though the computer gave the item a new id', (
      tester,
    ) async {
      // Live: "mango" made a card, but the open item kept its old copy (no Confirm) until it was opened again.
      final core = await open(tester);
      final first = {
        ...core.inboxItems['m1']!.first,
        'form': {...(core.inboxItems['m1']!.first['form'] as Map<String, Object?>)}..remove('card'),
      };
      core.inboxItems['m1'] = [first];
      core.inboxChange('m1', null);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('v2-waiting-0')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('inbox-run-yes')), findsNothing);

      const card = "I'll give step 2 your answer: \"mango\", and run step 2 again. Confirm?";
      core.v2Chat = (_) {
        core.inboxItems['m1'] = [
          {
            ...first,
            'id': 'i4b',
            'form': {...(first['form'] as Map<String, Object?>), 'card': card},
          },
        ];
        return {'kind': 'card', 'text': card};
      };
      await typeIn(tester, 'mango');
      await tester.pump();
      await tapIn(tester, const Key('inbox-run-send'));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('inbox-run-yes')), findsOneWidget);
      expect(find.text(card), findsOneWidget, reason: 'the card once, as the confirm it waits for');
      await close(tester);
    });

    testWidgets('do it here starts the blocker chat, and a granted screen starts it by itself', (tester) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('v2-waiting-0')));
      await tester.pumpAndSettle();

      await tapIn(tester, const Key('inbox-run-here'));
      await tester.pumpAndSettle();
      expect(core.sent.lastWhere((c) => c.$1 == 'plan_run_v2_chat').$2, {
        'projectId': 'p1',
        'blockerId': 4,
        'words': '',
        'doHere': true,
        'screen': false,
      });
      expect(find.text("The step's chat is at work; what it says comes in the run's timeline."), findsOneWidget);

      // A confirm that grants the screen: the chat goes to work on the computer's screen without another tap.
      final before = core.sent.where((c) => c.$1 == 'plan_run_v2_chat').length;
      core.v2Answer = (_) => {'kind': 'do_here', 'text': 'The screen is yours to use; the step goes on here now.'};
      await tapIn(tester, const Key('inbox-run-yes'));
      await tester.pumpAndSettle();
      final chats = core.sent.where((c) => c.$1 == 'plan_run_v2_chat').toList();
      expect(chats.length, before + 1);
      expect(chats.last.$2['doHere'], true);
      expect(chats.last.$2['screen'], true);
      expect(core.calls.where((c) => c.endsWith('inbox_answer')), isEmpty);
      await close(tester);
    });

    testWidgets('a plan the master does not keep as v2 shows nothing extra', (tester) async {
      final core = await open(tester, v2: false);
      expect(v2Calls(core), containsAll(['plan_run_v2_screen docs/PLAN.md', 'plan_run_v2_screen TODO.md']));
      expect(v2Calls(core).where((c) => c.startsWith('plan_run_v2_timeline')), isEmpty);
      expect(find.byType(V2RunView), findsNWidgets(2));
      expect(find.text('Doing now'), findsNothing);
      expect(find.text('Waiting for'), findsNothing);
      expect(find.text('docs/PLAN.md · 0 of 2 done'), findsOneWidget);
      await close(tester);
    });

    testWidgets('an older master that does not know the v2 commands shows nothing extra', (tester) async {
      final core = FakeCore();
      core.fail['plan_run_v2_screen'] = 'This master does not know the command plan_run_v2_screen.';
      final secrets = Secrets(MemoryBackend());
      final machines = Machines(secrets, read: readFake);
      await machines.keep(fakeMachine('m1', 'Office Mac'));
      core
        ..projects = [
          {'id': 'p1', 'name': 'website', 'path': '/home/me/website'},
        ]
        ..files = {'docs/PLAN.md': plan};
      await tester.pumpWidget(
        JagnarApp(coreVersion: '9.9.9', account: Account(secrets), machines: machines, links: core.links()),
      );
      core.road('m1', 'relay');
      await tester.pump();
      await tester.tap(find.byKey(const Key('machine-m1')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('project-p1')));
      await tester.pumpAndSettle();
      expect(find.text('Doing now'), findsNothing);
      expect(find.text('docs/PLAN.md · 0 of 2 done'), findsOneWidget);
      await close(tester);
    });
  });
}
