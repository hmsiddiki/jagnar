import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/links.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/rust/api/machines.dart' show PairedMachine;
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'secrets_test.dart' show fakeMachine, readFake;

/// A stand-in for the core's links: each open gives a stream the test drives; calls answer from `projects`.
class FakeCore {
  /// The open links' road streams, by machine id (the latest open).
  final roads = <String, StreamController<String>>{};
  final opened = <String>[];
  final closed = <String>[];
  int checks = 0;

  /// Machines whose open fails at once with this reason.
  final refuse = <String, String>{};
  var projects = <Map<String, Object?>>[];
  final calls = <String>[];

  /// Each call's command and arguments.
  final sent = <(String, Map<String, dynamic>)>[];

  /// The project's files (path → text) for files_markdown and files_read.
  var files = <String, String>{};

  /// Commands that fail with this text.
  final fail = <String, String>{};

  /// plan_run_watch: its answer, and the event streams handed out (the test sends events on the latest).
  Object? runView = const {'run': null, 'running': false};
  final watches = <StreamController<String>>[];

  /// inbox_watch and inbox_list: the Inbox's items by machine id, and the Inbox watches handed out.
  final inboxItems = <String, List<Map<String, Object?>>>{};
  final inboxWatches = <String, StreamController<String>>{};

  /// inbox_answer: what the master answers (null: it was answered elsewhere first); unset: the item answered.
  Object? Function(Map<String, dynamic> args)? inboxAnswer;

  /// plan_run_v2_answer: what the master answers (unset: a card to confirm).
  Object? Function(Map<String, dynamic> args)? v2Answer;
  Object? Function(Map<String, dynamic> args)? v2Chat;

  /// plan_run_v2_screen by plan file (unset: not a v2 plan), and plan_run_v2_timeline's lines by plan file (the
  /// lines after the asked id are given).
  final v2Screens = <String, Map<String, Object?>>{};
  final v2Lines = <String, List<Map<String, Object?>>>{};

  /// snapshots_changes: what the master answers.
  Object? changes = const {'changes': <Object>[], 'unseen': <Object>[], 'after': 'snap2'};

  /// agent_session_pictures by session; agent_session_picture by "session/n"; browser_agent_shot by session.
  final pictures = <String, List<Map<String, Object?>>>{};
  final pictureData = <String, String>{};
  final browserShots = <String, String>{};

  /// agent_sessions: the project's chats; agent_watch: each chat's session and stored lines, and the watches handed
  /// out by session (the test sends events on them); agent_start: the session it starts.
  var chats = <Map<String, Object?>>[];
  final chatLines = <String, List<String>>{};
  final chatWatches = <String, StreamController<String>>{};
  Map<String, Object?> started = const {'id': 'new1', 'title': 'Hello', 'status': 'running', 'model': 'm'};

  /// A master from before parts: agent_watch answers every line.
  var wholeChats = false;

  /// Step 58: chats handed over elsewhere: agent_watch on the old session names the newer one (`continuedBy`), and
  /// agent_start for a session answers [startedOn] (the master sent the message on to the newer session).
  final continuedBy = <String, Map<String, Object?>>{};
  Map<String, Object?>? startedOn;

  /// Step 60: a chat's handover as the master tells it, in agent_watch's answer for that session.
  final handovers = <String, Map<String, Object?>>{};

  /// agent_session_page over [chatLines]: `from` to the end, or `limit` lines before `before`.
  Map<String, Object?> _page(Map<String, dynamic> a) {
    final all = chatLines[a['sessionId']] ?? const <String>[];
    final from = a['from'] as int?;
    final end = from != null ? all.length : ((a['before'] as int?) ?? all.length).clamp(0, all.length);
    final start = from != null ? from.clamp(0, all.length) : (end - ((a['limit'] as int?) ?? 300)).clamp(0, end);
    return {
      'lines': all.sublist(start, end),
      'times': [for (var i = start; i < end; i++) 0],
      'from': start,
      'total': all.length,
    };
  }

  /// The master sends a chat event (`{"kind": "line", …}` or `{"kind": "session", …}`) to the session's watch.
  void chatEvent(String session, Map<String, Object?> e) => chatWatches[session]!.add(jsonEncode({'event': e}));

  /// Push tokens handed to machines (step 11): (machine, token).
  final tokens = <(String, String)>[];

  /// hello: each machine's own name (its host).
  final hosts = <String, String>{};

  Links links() => Links(
    giveToken: (id, token) async => tokens.add((id, token)),
    check: () => checks++,
    open: (kept) {
      final j = jsonDecode(kept) as Map<String, dynamic>;
      // One of the account's devices (PLAN-ACCOUNT-DEVICES 8) goes by `account:<its id>`, as in the core.
      final account = j['account'] as Map<String, dynamic>?;
      final id = account != null ? 'account:${account['device']}' : j['master_id'] as String;
      opened.add(id);
      final c = StreamController<String>(sync: true);
      roads[id] = c;
      final why = refuse[id];
      if (why != null) {
        scheduleMicrotask(() => c.addError(why));
      }
      return c.stream;
    },
    call: (id, cmd, args) async {
      calls.add('$id $cmd');
      sent.add((cmd, jsonDecode(args) as Map<String, dynamic>));
      final why = fail[cmd];
      if (why != null) throw why;
      return switch (cmd) {
        'hello' => jsonEncode({'name': 'Jagnar master', 'host': hosts[id] ?? ''}),
        'projects_list' => jsonEncode(projects),
        'files_markdown' => jsonEncode(files.keys.toList()),
        'files_read' => jsonEncode({'text': files[(jsonDecode(args) as Map)['path']] ?? ''}),
        'plan_run_start_kept' || 'plan_run_pause' || 'plan_run_stop' => 'null',
        'inbox_list' => jsonEncode(inboxItems[id] ?? const []),
        'inbox_mark_read' || 'inbox_remove' => 'null',
        'inbox_answer' => jsonEncode(_answer(id, jsonDecode(args) as Map<String, dynamic>)),
        'plan_run_v2_answer' => jsonEncode(
          v2Answer?.call(jsonDecode(args) as Map<String, dynamic>) ?? {'kind': 'card', 'text': 'A card. Confirm?'},
        ),
        'plan_run_v2_chat' => jsonEncode(
          v2Chat?.call(jsonDecode(args) as Map<String, dynamic>) ??
              {'kind': 'started', 'text': "The step's chat is at work; what it says comes in the run's timeline."},
        ),
        'plan_run_v2_screen' => jsonEncode(_v2Screen(_arg(args, 'file') as String? ?? '')),
        'plan_run_v2_timeline' => jsonEncode(_v2Timeline(jsonDecode(args) as Map<String, dynamic>)),
        'snapshots_changes' => jsonEncode(changes),
        'agent_session_pictures' => jsonEncode(pictures[_arg(args, 'sessionId')] ?? const []),
        'agent_session_picture' => jsonEncode(
          pictureData['${_arg(args, 'sessionId')}/${_arg(args, 'n')}'] ??
              (throw 'That picture is not in the session any more.'),
        ),
        'browser_agent_shot' => jsonEncode(browserShots[_arg(args, 'sessionId')] ?? (throw 'No screenshot yet.')),
        'agent_sessions' => jsonEncode(chats),
        'agent_start' => jsonEncode(_arg(args, 'sessionId') == null ? started : startedOn ?? chats.first),
        'agent_respond' || 'agent_interrupt' || 'agent_unwatch' => 'null',
        'agent_handover' || 'agent_handover_not_now' || 'agent_handover_note' => 'null',
        'agent_session_page' => jsonEncode(_page(jsonDecode(args) as Map<String, dynamic>)),
        _ => throw 'Unknown command',
      };
    },
    close: closed.add,
    watch: (id, cmd, args) {
      calls.add('$id $cmd');
      if (cmd == 'agent_watch') sent.add((cmd, jsonDecode(args) as Map<String, dynamic>));
      final c = StreamController<String>(sync: true);
      if (cmd == 'inbox_watch') {
        inboxWatches[id] = c;
        c.add(jsonEncode({'answer': inboxItems[id] ?? const []}));
      } else if (cmd == 'agent_watch') {
        final sid = _arg(args, 'sessionId') as String;
        chatWatches[sid] = c;
        final session = [...chats, started, ?startedOn, ...continuedBy.values].firstWhere((s) => s['id'] == sid);
        final a = jsonDecode(args) as Map<String, dynamic>;
        // A master from before parts (no watch names) answers the whole chat.
        c.add(
          jsonEncode({
            'answer': a['watchId'] == null || wholeChats
                ? {'session': session, 'lines': chatLines[sid] ?? const []}
                : {..._page(a), 'session': session, 'continuedBy': ?continuedBy[sid], 'handover': ?handovers[sid]},
          }),
        );
      } else {
        watches.add(c);
        c.add(jsonEncode({'answer': runView}));
      }
      return c.stream;
    },
  );

  Object? _v2Screen(String file) {
    final s = v2Screens[file];
    return {'plan': s != null, 'screen': s};
  }

  Object? _v2Timeline(Map<String, dynamic> args) {
    final after = (args['after'] as num?)?.toInt() ?? 0;
    final all = v2Lines[args['file']] ?? const [];
    return {
      'lines': [
        for (final l in all)
          if ((l['id'] as int) > after) l,
      ],
      'moreBefore': false,
    };
  }

  static Object? _arg(String args, String name) => (jsonDecode(args) as Map<String, dynamic>)[name];

  Object? _answer(String id, Map<String, dynamic> args) {
    final given = inboxAnswer;
    if (given != null) return given(args);
    final item = (inboxItems[id] ?? const []).where((i) => i['id'] == args['id']).firstOrNull;
    if (item == null || item['status'] != 'open') return null;
    final answer = args['answer'] as Map<String, dynamic>;
    final done = {...item, 'status': 'answered', 'answer': answer, 'answeredBy': args['by'], 'read': true};
    inboxItems[id] = [for (final i in inboxItems[id]!) i['id'] == args['id'] ? done : i];
    return done;
  }

  /// The master tells an Inbox change (null item: read the list again).
  void inboxChange(String id, Map<String, Object?>? item) => inboxWatches[id]!.add(
    jsonEncode({
      'event': {'change': item == null ? 'list' : 'item', 'item': item},
    }),
  );

  void road(String id, String road) => roads[id]!.add(road);

  /// The master sends a new run view on the latest watch.
  void view(Object? v) => watches.last.add(
    jsonEncode({
      'event': {'kind': 'view', 'view': v},
    }),
  );
}

Links fakeLinks() => FakeCore().links();

void main() {
  group('Links', () {
    test('a machine paired without a name is kept under its own name once it links', () async {
      final backend = MemoryBackend();
      final machines = Machines(Secrets(backend), read: readFake);
      await machines.keep(fakeMachine('m1', ''));
      await machines.keep(fakeMachine('m2', 'Office PC'));
      final core = FakeCore()..hosts.addAll({'m1': "Neel's Mac mini", 'm2': 'other'});
      final links = core.links()..onHost = machines.nameFromHost;
      links.keepUp(machines.value);
      core.roads['m1']!.add('direct');
      core.roads['m2']!.add('relay');
      await pumpEventQueue();
      expect(machines.value.map((m) => m.name), ['Neel\'s Mac mini', 'Office PC']);
      expect(core.calls.where((c) => c.endsWith(' hello')), ['m1 hello'], reason: 'a named machine is not asked');
      expect(backend.items['machine:m1'], contains("Neel's Mac mini"), reason: 'kept, so it shows after a restart');
      links.dispose();
    });

    testWidgets('tells the road, and a link that ends is tried again after a wait', (tester) async {
      final core = FakeCore();
      final links = core.links();
      final m = fakeMachine('m1', 'Office Mac');
      links.keepUp([m]);
      expect(links.stateOf('m1').road, Road.connecting);
      core.road('m1', 'relay');
      await tester.pump();
      expect(links.stateOf('m1').road, Road.relay);
      core.road('m1', 'direct');
      await tester.pump();
      expect(links.stateOf('m1').road, Road.direct);

      core.road('m1', 'closed');
      await tester.pump();
      expect(links.stateOf('m1').road, Road.offline);
      expect(links.stateOf('m1').why, 'The connection ended.');
      expect(core.opened, ['m1']);
      await tester.pump(const Duration(seconds: 4));
      expect(core.opened, ['m1'], reason: 'not before the first wait (5 s)');
      await tester.pump(const Duration(seconds: 2));
      expect(core.opened, ['m1', 'm1']);
      expect(links.stateOf('m1').road, Road.connecting);
      links.dispose();
    });

    testWidgets('a link that was up is tried again quietly for a minute, then shows as not reachable', (tester) async {
      final core = FakeCore();
      final links = core.links();
      links.keepUp([fakeMachine('m1', 'Office Mac')]);
      // Never up yet: a failure shows at once.
      core.roads['m1']!.addError('The relay could not be reached.');
      await tester.pump();
      expect(links.stateOf('m1').reconnecting, isFalse);
      await tester.pump(const Duration(seconds: 5));
      core.road('m1', 'relay');
      await tester.pump();
      core.road('m1', 'closed');
      await tester.pump();
      expect(links.stateOf('m1').road, Road.offline);
      expect(links.stateOf('m1').reconnecting, isTrue);
      // Tries again within the minute stay quiet, failed or not.
      await tester.pump(const Duration(seconds: 5));
      expect(links.stateOf('m1').road, Road.connecting);
      expect(links.stateOf('m1').reconnecting, isTrue);
      // Every try fails (each new opening is refused at once).
      var seen = 0;
      for (var i = 0; i < 50; i++) {
        if (core.opened.length > seen) {
          seen = core.opened.length;
          core.roads['m1']!.addError('The relay could not be reached.');
        }
        await tester.pump(const Duration(seconds: 1));
      }
      expect(links.stateOf('m1').reconnecting, isTrue);
      // Over a minute from the first loss: not reachable, with the core's words.
      await tester.pump(const Duration(seconds: 6));
      expect(links.stateOf('m1').reconnecting, isFalse);
      expect(links.stateOf('m1').road, Road.offline);
      expect(links.stateOf('m1').why, 'The relay could not be reached.');
      // Up again at the next try, and lost again: quiet again.
      final before = core.opened.length;
      while (core.opened.length == before) {
        await tester.pump(const Duration(seconds: 1));
      }
      core.road('m1', 'direct');
      await tester.pump();
      core.roads['m1']!.addError('The connection ended.');
      await tester.pump();
      expect(links.stateOf('m1').reconnecting, isTrue);
      links.dispose();
    });

    testWidgets('a refused open says why; the waits grow; up again starts the waits over', (tester) async {
      final core = FakeCore()..refuse['m1'] = 'The relay could not be reached.';
      final links = core.links();
      links.keepUp([fakeMachine('m1', 'Office Mac')]);
      await tester.pump();
      expect(links.stateOf('m1').why, 'The relay could not be reached.');
      await tester.pump(const Duration(seconds: 5));
      expect(core.opened.length, 2);
      await tester.pump();
      await tester.pump(const Duration(seconds: 14));
      expect(core.opened.length, 2, reason: 'the second wait is 15 s');
      await tester.pump(const Duration(seconds: 1));
      expect(core.opened.length, 3);
      core.refuse.clear();
      await tester.pump();
      await tester.pump(const Duration(seconds: 30));
      expect(core.opened.length, 4, reason: 'the third wait is 30 s');
      core.road('m1', 'relay');
      await tester.pump();
      core.road('m1', 'closed');
      await tester.pump(const Duration(seconds: 5));
      expect(core.opened.length, 5, reason: 'up again: back to the first wait');
      links.dispose();
    });

    testWidgets('a computer that removed this phone is never tried again, until a new pairing', (tester) async {
      const removed = 'This device is no longer paired with that computer.';
      final core = FakeCore()..refuse['m1'] = removed;
      final links = core.links();
      final m = fakeMachine('m1', 'Office Mac');
      links.keepUp([m]);
      await tester.pump();
      expect(links.stateOf('m1').unpaired, isTrue);
      await tester.pump(const Duration(minutes: 5));
      expect(core.opened.length, 1, reason: 'no tries');
      links.toBackground();
      links.toFront([m]);
      await tester.pump(const Duration(minutes: 1));
      expect(core.opened.length, 1, reason: 'not even back in front');
      // Paired anew with the same computer: the new pairing is tried.
      core.refuse.clear();
      final again = PairedMachine(
        id: m.id,
        name: m.name,
        relay: m.relay,
        keptName: m.keptName,
        kept: m.kept.replaceFirst('p-m1', 'p-m1-new'),
      );
      links.keepUp([again]);
      expect(core.opened.length, 2);
      core.road('m1', 'relay');
      await tester.pump();
      expect(links.stateOf('m1').up, isTrue);
      links.dispose();
    });

    testWidgets('no tries in the background; back in front every machine without a link is tried at once', (
      tester,
    ) async {
      final core = FakeCore();
      final links = core.links();
      final a = fakeMachine('a', 'Office Mac'), b = fakeMachine('b', 'Laptop');
      links.keepUp([a, b]);
      core.road('a', 'relay');
      core.road('b', 'direct');
      await tester.pump();
      links.toBackground();
      core.road('a', 'closed');
      await tester.pump(const Duration(minutes: 5));
      expect(core.opened, ['a', 'b'], reason: 'nothing tried in the background');
      links.toFront([a, b]);
      expect(core.opened, ['a', 'b', 'a'], reason: 'only the one without a link');
      expect(core.checks, 1, reason: 'b still shows up: the open links are checked at once');
      links.dispose();
    });

    testWidgets('back in front with no link up, nothing is checked', (tester) async {
      final core = FakeCore();
      final links = core.links();
      final a = fakeMachine('a', 'Office Mac');
      links.keepUp([a]);
      core.road('a', 'relay');
      await tester.pump();
      links.toBackground();
      core.road('a', 'closed');
      await tester.pump();
      links.toFront([a]);
      expect(core.checks, 0);
      links.dispose();
    });

    testWidgets('a machine no longer kept is closed and forgotten', (tester) async {
      final core = FakeCore();
      final links = core.links();
      links.keepUp([fakeMachine('a', 'Office Mac'), fakeMachine('b', 'Laptop')]);
      links.keepUp([fakeMachine('b', 'Laptop')]);
      expect(core.closed, ['a']);
      expect(links.stateOf('a').road, Road.offline);
      links.dispose();
      expect(core.closed, ['a', 'b']);
    });

    test('projects come from the master, by name', () async {
      final core = FakeCore()
        ..projects = [
          {'id': 'p2', 'name': 'website', 'path': '/w'},
          {'id': 'p1', 'name': 'Api', 'path': '/a', 'missing': true},
        ];
      final list = await core.links().projects('m1');
      expect([for (final p in list) p.id], ['p1', 'p2']);
      expect(list.first.missing, isTrue);
      expect(core.calls, ['m1 projects_list']);
    });
  });

  group('Machines tab', () {
    Future<(FakeCore, Machines)> start(WidgetTester tester) async {
      final core = FakeCore()
        ..projects = [
          {'id': 'p1', 'name': 'website', 'path': '/home/me/website'},
          {'id': 'p2', 'name': 'old', 'path': '/home/me/old', 'missing': true},
        ];
      final secrets = Secrets(MemoryBackend());
      final machines = Machines(secrets, read: readFake);
      await machines.keep(fakeMachine('m1', 'Office Mac'));
      await tester.pumpWidget(
        JagnarApp(coreVersion: '9.9.9', account: Account(secrets), machines: machines, links: core.links()),
      );
      return (core, machines);
    }

    testWidgets('a computer that removed this phone says so, and tapping it offers to forget it', (tester) async {
      final (core, machines) = await start(tester);
      core.road('m1', 'closed');
      core.refuse['m1'] = 'This device is no longer paired with that computer.';
      await tester.pump(const Duration(seconds: 5));
      await tester.pump();
      expect(find.text('This computer removed this phone. Forget it here and pair again.'), findsOneWidget);
      await tester.tap(find.byKey(const Key('machine-m1')));
      await tester.pumpAndSettle();
      expect(find.text('Forget Office Mac?'), findsOneWidget);
      expect(core.calls, isNot(contains('m1 projects_list')));
      await tester.tap(find.byKey(const Key('forget-machine')));
      await tester.pumpAndSettle();
      expect(machines.value, isEmpty);
      expect(core.closed, ['m1']);
      expect(find.text('No computers yet'), findsOneWidget);
    });

    testWidgets('shows how each machine is reached, and picking a project takes it to Runs', (tester) async {
      final (core, _) = await start(tester);
      expect(find.text('Connecting…'), findsOneWidget);
      core.road('m1', 'direct');
      await tester.pump();
      expect(find.text('On this network'), findsOneWidget);
      core.road('m1', 'relay');
      await tester.pump();
      expect(find.text('Through the relay'), findsOneWidget);

      await tester.tap(find.byKey(const Key('machine-m1')));
      await tester.pumpAndSettle();
      expect(find.text('website'), findsOneWidget);
      expect(find.text('Folder not found on the computer'), findsOneWidget);
      await tester.tap(find.byKey(const Key('project-p2')));
      await tester.pumpAndSettle();
      expect(find.text('website'), findsOneWidget, reason: 'a missing project cannot be picked');

      await tester.tap(find.byKey(const Key('project-p1')));
      await tester.pumpAndSettle();
      expect(find.text('website on Office Mac'), findsOneWidget);
      expect(find.text('No plans yet'), findsOneWidget);
    });

    testWidgets('an unreachable machine says why; Try again opens it again and the projects come when it is up', (
      tester,
    ) async {
      final (core, _) = await start(tester);
      core.road('m1', 'closed');
      await tester.pump();
      expect(find.text('Not reachable: The connection ended.'), findsOneWidget);

      // Opening an offline machine tries it again at once.
      await tester.tap(find.byKey(const Key('machine-m1')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 500));
      expect(core.opened, ['m1', 'm1']);
      core.road('m1', 'closed');
      await tester.pump();
      expect(find.text('Not connected'), findsOneWidget);
      await tester.tap(find.byKey(const Key('try-again')));
      await tester.pump();
      expect(core.opened, ['m1', 'm1', 'm1']);
      core.road('m1', 'relay');
      await tester.pumpAndSettle();
      expect(find.text('website'), findsOneWidget);
    });

    testWidgets('back in front, a machine whose link Android closed is opened again', (tester) async {
      final (core, _) = await start(tester);
      core.road('m1', 'relay');
      await tester.pump();
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
      core.road('m1', 'closed');
      await tester.pump(const Duration(minutes: 2));
      expect(core.opened, ['m1']);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pump();
      expect(core.opened, ['m1', 'm1']);
      // It had been reached before: tried again quietly, not shown as a failure (PLAN-MULTI-RELAY 9).
      expect(find.text('Reconnecting…'), findsOneWidget);
      core.road('m1', 'relay');
      await tester.pump();
    });

    testWidgets('a forgotten machine is closed', (tester) async {
      final (core, machines) = await start(tester);
      await machines.forget(machines.value.single);
      await tester.pump();
      expect(core.closed, ['m1']);
      expect(find.text('No computers yet'), findsOneWidget);
    });
  });
}
