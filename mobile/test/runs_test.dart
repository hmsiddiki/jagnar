import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/runs.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show FakeCore;
import 'secrets_test.dart' show fakeMachine, readFake;

const plan = '''# Plan

## First

- [x] **1. Shell** (done)
  - Validate: tests
- [x] **2. Sign-in**
- [-] **3. Runs**
  - [ ] not a step: indented
- [ ] 4. Inbox
- [!] **4a. Lost phone**
''';

Map<String, Object?> attempt(double cost, int input, int output) => {
  'model': 'm',
  'costUsd': cost,
  'inputTokens': input,
  'outputTokens': output,
  'seconds': 1,
};

/// A RunView as the master sends it.
Map<String, Object?> view({
  String status = 'running',
  bool running = true,
  bool pausing = false,
  bool stopping = false,
  String step3 = 'running',
  String? error,
}) => {
  'projectId': 'p1',
  'run': {
    'file': 'docs/PLAN.md',
    'status': status,
    'steps': [
      {
        'number': '1',
        'title': 'Shell',
        'status': 'done',
        'attempts': [attempt(0.5, 1000, 200)],
      },
      {
        'number': '2',
        'title': 'Sign-in',
        'status': 'done',
        'attempts': [attempt(0.25, 500, 300)],
      },
      {
        'number': '3',
        'title': 'Runs',
        'status': step3,
        'attempts': [attempt(0.1, 600, 0)],
      },
      {'number': '4', 'title': 'Inbox', 'status': 'waiting', 'attempts': <Object>[]},
    ],
    'deciderCalls': [
      {'model': 'd', 'costUsd': 0.15},
    ],
  },
  'running': running,
  'pausing': pausing,
  'stopping': stopping,
  'currentModel': running ? 'sonnet' : '',
  'error': error,
  'waitingAnswers': 0,
};

void main() {
  group('plans', () {
    test('plan files are found like the window finds them, the most likely first', () {
      expect(
        findPlans([
          'src/notes.md',
          'docs/PLAN-MOBILE.md',
          'PLAN.md',
          'PLAN.archive.md',
          'node_modules/x/TODO.md',
          'DEVELOPMENT-TASKLIST.md',
          'docs/roadmap.md',
        ]),
        ['DEVELOPMENT-TASKLIST.md', 'PLAN.md', 'docs/PLAN-MOBILE.md', 'docs/roadmap.md'],
      );
    });

    test('steps are read with their marks, numbers and titles', () {
      final steps = parseSteps(plan);
      expect([for (final s in steps) s.mark], ['x', 'x', '-', ' ', '!']);
      expect([for (final s in steps) s.number], ['1', '2', '3', '4', '4a']);
      expect(steps.first.title, 'Shell');
      expect(steps[3].title, 'Inbox');
    });

    test('a run view: the step at work, and cost and tokens over attempts and the decider', () {
      final r = RunState.fromJson(view());
      expect(r.current?.label, '3. Runs');
      expect(r.doneSteps, 2);
      expect(r.costUsd, closeTo(1.0, 1e-9));
      expect(r.inputTokens, 2100);
      expect(r.outputTokens, 500);
      expect(statusText(r), 'Running');
      expect(statusText(RunState.fromJson(view(status: 'paused', running: false))), 'Paused');
      expect(statusText(RunState.fromJson(view(status: 'done', running: false, stopping: true))), 'Done');
      expect(statusText(RunState.fromJson(view(stopping: true))), 'Stopping…');
      expect(RunState.fromJson({'run': null}).file, isNull);
      expect(tokensText(2100), '2.1k');
      expect(costText(1), '\$1.00');
    });
  });

  group('Runs tab', () {
    Future<FakeCore> open(WidgetTester tester, {Object? runView}) async {
      final core = FakeCore()
        ..projects = [
          {'id': 'p1', 'name': 'website', 'path': '/home/me/website'},
        ]
        ..files = {'docs/PLAN.md': plan, 'README.md': '# hi', 'TODO.md': '- [x] **1. All done**'};
      if (runView != null) core.runView = runView;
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

    List<String> sent(FakeCore core) => [
      for (final (cmd, args) in core.sent)
        if (cmd.startsWith('plan_run') && !cmd.startsWith('plan_run_v2_'))
          '$cmd ${args['projectId']} ${args['file'] ?? ''}'.trim(),
    ];

    testWidgets('lists the plans with how far each is, and Start starts one with the kept settings', (tester) async {
      final core = await open(tester);
      expect(find.text('website on Office Mac'), findsOneWidget);
      expect(find.text('docs/PLAN.md · 2 of 5 done'), findsOneWidget);
      expect(find.text('1 of 1 done'), findsOneWidget);
      expect(find.byKey(const Key('start-TODO.md')), findsNothing, reason: 'nothing left to run');
      expect(find.text('README.md'), findsNothing);
      expect(core.calls, contains('m1 plan_run_watch'));
      expect(find.byKey(const Key('run-card')), findsNothing, reason: 'no run yet');

      await tester.tap(find.byKey(const Key('start-docs/PLAN.md')));
      await tester.pump();
      expect(sent(core), ['plan_run_start_kept p1 docs/PLAN.md']);

      // The master's news: the run goes, step by step, with its cost and tokens.
      core.view(view());
      await tester.pump();
      expect(find.text('Running'), findsOneWidget);
      expect(find.text('Step 3. Runs'), findsOneWidget);
      expect(find.text('\$1.00 · 2.1k in · 500 out · sonnet'), findsOneWidget);
      // The whole plan's steps (2 of the file's 5 done), not only the 4 the run works (owner report: a run of the
      // last 2 steps of an 8-step plan showed "2 of 2").
      expect(tester.widget<LinearProgressIndicator>(find.byKey(const Key('run-progress'))).value, 0.4);
      expect(find.byKey(const Key('start-docs/PLAN.md')), findsNothing, reason: 'one run at a time');

      await tester.tap(find.byKey(const Key('run-steps')));
      await tester.pumpAndSettle();
      expect(find.text('4. Inbox'), findsOneWidget);
      expect(find.text('done · \$0.50 · 1.2k tokens'), findsOneWidget);
    });

    testWidgets('Pause and Stop go to the master; a paused run resumes', (tester) async {
      final core = await open(tester, runView: view());
      expect(find.text('Step 3. Runs'), findsOneWidget);
      await tester.tap(find.byKey(const Key('run-pause')));
      await tester.pump();
      core.view(view(pausing: true));
      await tester.pump();
      expect(find.text('Pausing…'), findsOneWidget);
      expect(tester.widget<OutlinedButton>(find.byKey(const Key('run-pause'))).onPressed, isNull);

      await tester.tap(find.byKey(const Key('run-stop')));
      await tester.pump();
      expect(sent(core), ['plan_run_pause p1', 'plan_run_stop p1']);

      core.view(view(status: 'paused', running: false, step3: 'waiting'));
      await tester.pump();
      expect(find.text('Paused'), findsOneWidget);
      expect(find.text('2 of 5 steps done'), findsOneWidget);
      expect(find.byKey(const Key('run-stop')), findsNothing);
      expect(find.byKey(const Key('start-docs/PLAN.md')), findsNothing, reason: 'Resume, not a new start');
      await tester.tap(find.byKey(const Key('run-resume')));
      await tester.pump();
      expect(sent(core).last, 'plan_run_start_kept p1 docs/PLAN.md');
    });

    // Owner report: a run that ended waiting for the owner showed no Resume on its card (only a paused one did).
    for (final status in ['needs-you', 'stopped', 'failed']) {
      testWidgets('a $status run with steps left resumes from its card, as in the window', (tester) async {
        final core = await open(
          tester,
          runView: view(status: status, running: false, step3: 'waiting'),
        );
        expect(find.byKey(const Key('run-resume')), findsOneWidget);
        expect(find.byKey(const Key('start-docs/PLAN.md')), findsNothing, reason: 'Resume, not a second Start');
        await tester.tap(find.byKey(const Key('run-resume')));
        await tester.pump();
        expect(sent(core).last, 'plan_run_start_kept p1 docs/PLAN.md');
      });
    }

    testWidgets('a run whose plan has every step done has nothing to resume or start', (tester) async {
      final core = await open(
        tester,
        runView: view(status: 'stopped', running: false, step3: 'done'),
      );
      core.files['docs/PLAN.md'] = plan.replaceAll(RegExp(r'- \[[ !-]\]'), '- [x]');
      await tester.drag(find.byKey(const Key('run-card')), const Offset(0, 300));
      await tester.pumpAndSettle();
      expect(find.text('5 of 5 steps done'), findsOneWidget);
      expect(find.byKey(const Key('run-resume')), findsNothing);
      expect(find.byKey(const Key('start-docs/PLAN.md')), findsNothing);
    });

    testWidgets('a start the master refuses says why', (tester) async {
      final core = await open(tester);
      core.fail['plan_run_start_kept'] = 'This project has not been run from a computer yet.';
      await tester.tap(find.byKey(const Key('start-docs/PLAN.md')));
      await tester.pump();
      await tester.pump();
      expect(find.text('This project has not been run from a computer yet.'), findsOneWidget);
    });

    testWidgets('an ended run reads the plans again; a lost link is watched again when it is back', (tester) async {
      final core = await open(tester, runView: view());
      final reads = core.sent.where((c) => c.$1 == 'files_markdown').length;
      core.files['docs/PLAN.md'] = plan.replaceFirst('- [-] **3.', '- [x] **3.');
      core.view(view(status: 'done', running: false, step3: 'done', error: 'A check failed.'));
      await tester.pumpAndSettle();
      expect(core.sent.where((c) => c.$1 == 'files_markdown').length, reads + 1);
      expect(find.text('docs/PLAN.md · 3 of 5 done'), findsOneWidget);
      expect(find.text('Done'), findsOneWidget);
      expect(find.text('A check failed.'), findsOneWidget);

      core.road('m1', 'closed');
      await tester.pump();
      // A link that was up is tried again quietly first (PLAN-MULTI-RELAY 9).
      expect(find.text('Reconnecting…'), findsOneWidget);
      expect(tester.widget<TextButton>(find.byKey(const Key('start-docs/PLAN.md'))).onPressed, isNull);
      await tester.pump(const Duration(seconds: 5));
      core.road('m1', 'direct');
      await tester.pumpAndSettle();
      expect(core.watches.length, 2);
      core.view(view());
      await tester.pump();
      expect(find.text('Step 3. Runs'), findsOneWidget);
    });
  });
}
