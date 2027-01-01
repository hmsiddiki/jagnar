import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/attach.dart';
import 'package:jagnar/src/chat.dart';
import 'package:jagnar/src/lock.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:jagnar/theme.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show FakeCore;
import 'lock_test.dart' show FakeCheck;
import 'secrets_test.dart' show fakeMachine, readFake;

String line(Map<String, Object?> v) => jsonEncode(v);

final said = line({'type': 'jagnar_user', 'text': 'What does main.rs do?'});
final answered = line({
  'type': 'assistant',
  'message': {
    'content': [
      {'type': 'text', 'text': 'It starts the server.'},
      {
        'type': 'tool_use',
        'id': 't1',
        'name': 'Bash',
        'input': {'command': 'cargo test\nmore'},
      },
      {'type': 'tool_use', 'id': 't2', 'name': 'mcp__jagnar__screen_look', 'input': <String, Object?>{}},
    ],
  },
});
final t1Failed = line({
  'type': 'user',
  'message': {
    'content': [
      {'type': 'tool_result', 'tool_use_id': 't1', 'is_error': true, 'content': 'no'},
    ],
  },
});
final asks = line({
  'type': 'control_request',
  'request_id': 'r1',
  'request': {
    'subtype': 'can_use_tool',
    'tool_name': 'Write',
    'input': {'file_path': 'notes.txt', 'content': 'x'},
  },
});
String delta(String text) => line({
  'type': 'stream_event',
  'event': {
    'type': 'content_block_delta',
    'delta': {'type': 'text_delta', 'text': text},
  },
});

/// A working chat's progress bar never settles: the page's move and the answers are waited for by time.
Future<void> moving(WidgetTester tester) async {
  for (var i = 0; i < 6; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
}

void main() {
  group('reading a chat', () {
    test('messages, answers, tools, asks and their answers, stops and errors', () {
      final r = ChatReader();
      for (final l in [said, answered, t1Failed, asks]) {
        r.add(l);
      }
      expect(r.items.length, 5);
      expect((r.items[0] as Said).text, 'What does main.rs do?');
      expect((r.items[1] as Answer).text, 'It starts the server.');
      final bash = r.items[2] as ToolUse;
      expect((bash.name, bash.detail, bash.failed), ('Bash', 'cargo test', true));
      expect((r.items[3] as ToolUse).name, 'screen_look');
      final ask = r.items[4] as Ask;
      expect((ask.tool, ask.detail, ask.allowed), ('Write', 'notes.txt', null));
      expect(r.open(ask, const ChatSession(id: 's', status: 'waiting')), isTrue);
      expect(
        r.open(ask, const ChatSession(id: 's', status: 'idle')),
        isFalse,
        reason: 'answered elsewhere',
      );

      r.add(line({'type': 'jagnar_permission', 'request_id': 'r1', 'allow': true}));
      expect((r.items[4] as Ask).allowed, isTrue);

      // A stored line that also came live is shown once.
      expect(r.add(said), isFalse);
      expect(r.items.length, 5);

      // Text as it is written, until the whole message comes.
      r.add(delta('Wor'));
      r.add(delta('king'));
      expect(r.live, 'Working');
      r.add(line({'type': 'jagnar_interrupted'}));
      expect(r.live, '');
      expect((r.items.last as Note).text, 'Stopped.');
      r.add(line({'type': 'result', 'is_error': true, 'result': 'Out of credit.'}));
      expect((r.items.last as Note).bad, isTrue);
      expect(r.add('not json'), isFalse);
      expect(r.add(line({'type': 'system', 'subtype': 'init'})), isFalse);
    });
  });

  group('Chat tab', () {
    Future<FakeCore> open(WidgetTester tester, {AppLock? lock}) async {
      final core = FakeCore()
        ..projects = [
          {'id': 'p1', 'name': 'website', 'path': '/home/me/website'},
        ]
        ..chats = [
          {
            'id': 's1',
            'title': 'Main file',
            'agent': 'claude-code',
            'model': 'claude-opus-5-5',
            'mode': 'acceptEdits',
            'status': 'idle',
            'cost_usd': 0.25,
            'updated_at': DateTime.now().millisecondsSinceEpoch ~/ 1000,
          },
        ]
        ..chatLines['s1'] = [said, answered];
      final secrets = Secrets(MemoryBackend());
      final machines = Machines(secrets, read: readFake);
      await machines.keep(fakeMachine('m1', 'Office Mac'));
      await tester.pumpWidget(
        JagnarApp(coreVersion: '9.9.9', account: Account(secrets), machines: machines, links: core.links(), lock: lock),
      );
      core.road('m1', 'relay');
      await tester.pump();
      await tester.tap(find.byKey(const Key('machine-m1')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('project-p1')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Chat'));
      await tester.pumpAndSettle();
      return core;
    }

    List<Map<String, dynamic>> starts(FakeCore core) => [
      for (final (cmd, args) in core.sent)
        if (cmd == 'agent_start') args,
    ];

    testWidgets('without a project it says to pick one', (tester) async {
      final secrets = Secrets(MemoryBackend());
      await tester.pumpWidget(
        JagnarApp(
          coreVersion: '9.9.9',
          account: Account(secrets),
          machines: Machines(secrets, read: readFake),
          links: FakeCore().links(),
        ),
      );
      await tester.tap(find.text('Chat'));
      await tester.pumpAndSettle();
      expect(find.text('No chat open'), findsOneWidget);
    });

    testWidgets('lists the chats; one opens live and a message goes on in it', (tester) async {
      final core = await open(tester);
      expect(find.text('Main file'), findsOneWidget);
      expect(find.textContaining('Ready · Opus 5.5 · just now'), findsOneWidget);

      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      expect(core.calls, contains('m1 agent_watch'));
      expect(find.text('What does main.rs do?'), findsOneWidget);
      expect(find.text('It starts the server.'), findsOneWidget);
      expect(find.text('Bash · cargo test'), findsOneWidget);
      expect(find.text('Opus 5.5 · Edit automatically'), findsOneWidget, reason: 'the chat keeps its own');
      expect(find.byKey(const Key('chat-text-bigger')), findsOneWidget, reason: 'step 54: the chat\'s text size');
      expect(find.byKey(const Key('chat-read-aloud')), findsOneWidget, reason: 'step 56: the speaker beside − / +');

      await tester.enterText(find.byKey(const Key('chat-input')), 'And the tests?');
      await tester.tap(find.byKey(const Key('chat-send')));
      await tester.pumpAndSettle();
      final s = starts(core).single;
      expect(
        (s['projectId'], s['sessionId'], s['prompt'], s['model'], s['mode'], s['agent']),
        ('p1', 's1', 'And the tests?', 'claude-opus-5-5', 'acceptEdits', 'claude-code'),
      );
      expect(s.containsKey('onEvent'), isFalse, reason: 'the watch carries the events');

      // The master tells the watchers: the message, the turn working, the text as it comes, the answer.
      core.chatEvent('s1', {
        'kind': 'line',
        'line': line({'type': 'jagnar_user', 'text': 'And the tests?'}),
      });
      core.chatEvent('s1', {
        'kind': 'session',
        'session': {...core.chats.first, 'status': 'running', 'cost_usd': 0.5},
      });
      core.chatEvent('s1', {'kind': 'line', 'line': delta('They pass')});
      await tester.pump();
      expect(find.text('And the tests?'), findsOneWidget);
      expect(find.text('Working'), findsOneWidget);
      expect(find.text('\$0.50'), findsOneWidget);
      expect(find.byKey(const Key('chat-live')), findsOneWidget);

      await tester.tap(find.byKey(const Key('chat-stop')));
      await tester.pump();
      expect(core.sent.last.$1, 'agent_interrupt');
      expect(core.sent.last.$2['sessionId'], 's1');
    });

    testWidgets('picked images and text files go with the message; zip and big files are refused', (tester) async {
      PickedFile file(String name, List<int> b, {int? size}) =>
          (name: name, size: size ?? b.length, read: () async => Uint8List.fromList(b));
      final png = [0x89, 0x50, 0x4e, 0x47];
      pickFiles = () async => [
        file('shot.png', png),
        file('index.php', utf8.encode('<?php echo 1;')),
        file('site.zip', [0x50, 0x4b]),
        file('dump.sql', [], size: maxTextBytes + 1),
      ];
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('chat-attach')));
      await tester.pumpAndSettle();
      expect(find.text('shot.png'), findsOneWidget);
      expect(find.text('index.php'), findsOneWidget);
      final said = tester.widget<Text>(find.byKey(const Key('chat-error'))).data!;
      expect(said, contains('site.zip is an archive'));
      expect(said, contains('dump.sql is over 200 KB'));

      // One taken back before sending.
      await tester.tap(find.descendant(of: find.byKey(const Key('chat-file-1')), matching: find.byTooltip('Remove')));
      await tester.pumpAndSettle();
      expect(find.text('index.php'), findsNothing);

      await tester.enterText(find.byKey(const Key('chat-input')), 'What is on this screen?');
      await tester.tap(find.byKey(const Key('chat-send')));
      await tester.pumpAndSettle();
      final files = starts(core).single['files'] as List;
      expect(files, [
        {'name': 'shot.png', 'kind': 'image', 'mediaType': 'image/png', 'data': base64Encode(png)},
      ]);
      expect(find.text('shot.png'), findsNothing, reason: 'sent: the next message starts empty');
    });

    testWidgets('a sent message shows its images and file names, the images loaded from the master', (tester) async {
      final core = await open(tester);
      core.chatLines['s1'] = [
        line({
          'type': 'jagnar_user',
          'text': 'Why is the Mac unnamed?',
          'attachments': ['phone.png', 'notes.php'],
          'images': [
            {'name': 'phone.png', 'file': 'ab12.png'},
          ],
        }),
      ];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await moving(tester);
      expect(find.text('Why is the Mac unnamed?'), findsOneWidget);
      expect(find.byKey(const Key('sent-image-ab12.png')), findsOneWidget);
      expect(find.byKey(const Key('sent-file-notes.php')), findsOneWidget);
      expect(find.byKey(const Key('sent-file-phone.png')), findsNothing, reason: 'an image is shown, not named');
      expect(core.sent.where((c) => c.$1 == 'attachment_image').map((c) => c.$2), [
        {'file': 'ab12.png'},
      ]);
      // The master no longer has it: a sign, not an error.
      expect(find.byIcon(Icons.broken_image_outlined), findsOneWidget);
    });

    testWidgets('a question for permission is answered from the phone', (tester) async {
      final core = await open(tester);
      core.chats = [
        {...core.chats.first, 'status': 'waiting'},
      ];
      core.chatLines['s1'] = [said, asks];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await moving(tester);
      expect(find.text('Waits for your answer'), findsWidgets);
      expect(find.text('The agent asks to use Write'), findsOneWidget);
      await tester.tap(find.byKey(const Key('allow-r1')));
      await tester.pump();
      expect(core.sent.last.$1, 'agent_respond');
      expect(core.sent.last.$2, {'sessionId': 's1', 'requestId': 'r1', 'allow': true, 'remember': ''});

      core.chatEvent('s1', {
        'kind': 'line',
        'line': line({'type': 'jagnar_permission', 'request_id': 'r1', 'allow': true}),
      });
      await tester.pump();
      expect(find.byKey(const Key('allow-r1')), findsNothing);
      expect(find.text('Allowed'), findsOneWidget);
    });

    testWidgets('an agent question shows its words and options and is answered with them, not a bare Allow', (
      tester,
    ) async {
      // Seen live 2026-12-14: the phone showed the agent's questions as "asks to use AskUserQuestion" with Allow and
      // Deny, Allow sent no answers and the agent went on guessing.
      final core = await open(tester);
      core.chats = [
        {...core.chats.first, 'status': 'waiting'},
      ];
      core.chatLines['s1'] = [
        said,
        line({
          'type': 'control_request',
          'request_id': 'q1',
          'request': {
            'subtype': 'can_use_tool',
            'tool_name': 'AskUserQuestion',
            'input': {
              'questions': [
                {
                  'question': 'Which green is Sea green?',
                  'header': 'Greens',
                  'multiSelect': false,
                  'options': [
                    {'label': 'The deep one', 'description': 'Blue-green'},
                    {'label': 'The pale one', 'description': 'Soft green'},
                  ],
                },
                {
                  'question': 'Which pages?',
                  'header': 'Pages',
                  'multiSelect': true,
                  'options': [
                    {'label': 'Shop', 'description': ''},
                    {'label': 'Cart', 'description': ''},
                  ],
                },
              ],
            },
          },
        }),
      ];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await moving(tester);
      expect(find.text('2 questions for you'), findsOneWidget);
      expect(find.text('Which green is Sea green?'), findsOneWidget);
      expect(find.byKey(const Key('allow-q1')), findsNothing, reason: 'a question has no bare Allow');
      await tester.ensureVisible(find.byKey(const Key('q1-0-The pale one')));
      await tester.tap(find.byKey(const Key('q1-0-The pale one')));
      await tester.ensureVisible(find.byKey(const Key('q1-1-Shop')));
      await tester.tap(find.byKey(const Key('q1-1-Shop')));
      await tester.tap(find.byKey(const Key('q1-1-Cart')));
      await tester.enterText(find.byKey(const Key('q1-1-own')), 'and a contact page');
      await tester.pump();
      await tester.ensureVisible(find.byKey(const Key('answer-q1')));
      await moving(tester);
      await tester.tap(find.byKey(const Key('answer-q1')));
      await tester.pump();
      expect(core.sent.last.$1, 'agent_respond');
      expect(core.sent.last.$2, {
        'sessionId': 's1',
        'requestId': 'q1',
        'answers': {'Which green is Sea green?': 'The pale one', 'Which pages?': 'Shop, Cart. and a contact page'},
      });

      core.chatEvent('s1', {
        'kind': 'line',
        'line': line({
          'type': 'jagnar_permission',
          'request_id': 'q1',
          'allow': true,
          'answers': {'Which green is Sea green?': 'The pale one', 'Which pages?': 'Shop'},
        }),
      });
      await tester.pump();
      expect(find.byKey(const Key('answer-q1')), findsNothing);
      expect(find.text('The pale one'), findsWidgets, reason: 'the answer shows under its question');
    });

    testWidgets('a picture the agent opened shows in the chat, loaded from the master', (tester) async {
      final core = await open(tester);
      core.chatLines['s1'] = [
        said,
        line({
          'type': 'assistant',
          'message': {
            'content': [
              {
                'type': 'tool_use',
                'id': 'p1',
                'name': 'Read',
                'input': {'file_path': 'greens.jpg'},
              },
            ],
          },
        }),
        line({
          'type': 'user',
          'message': {
            'content': [
              {
                'type': 'tool_result',
                'tool_use_id': 'p1',
                'content': [
                  {'type': 'image', 'file': 'cd34.jpg'},
                ],
              },
            ],
          },
        }),
      ];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await moving(tester);
      expect(find.byKey(const Key('sent-image-cd34.jpg')), findsOneWidget);
      expect(core.sent.where((c) => c.$1 == 'attachment_image').map((c) => c.$2), [
        {'file': 'cd34.jpg'},
      ]);
    });

    testWidgets('a screen act can be allowed for the rest of the job', (tester) async {
      final core = await open(tester);
      core.chats = [
        {...core.chats.first, 'status': 'waiting'},
      ];
      core.chatLines['s1'] = [
        said,
        line({
          'type': 'control_request',
          'request_id': 'r2',
          'request': {
            'subtype': 'can_use_tool',
            'tool_name': 'mcp__jagnar__screen_act',
            'input': {
              'acts': [
                {'act': 'click', 'part': 3, 'why': 'add'},
              ],
              'say': 'Create the bucket?',
            },
          },
        }),
      ];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await moving(tester);
      expect(find.text('Allow for this job'), findsOneWidget);
      await tester.tap(find.byKey(const Key('allow-job-r2')));
      await tester.pump();
      expect(core.sent.last.$1, 'agent_respond');
      expect(core.sent.last.$2, {'sessionId': 's1', 'requestId': 'r2', 'allow': true, 'remember': 'job'});

      core.chatEvent('s1', {
        'kind': 'line',
        'line': line({'type': 'jagnar_permission', 'request_id': 'r2', 'allow': true}),
      });
      await tester.pump();
      expect(find.byKey(const Key('allow-job-r2')), findsNothing);
      expect(find.text('Allowed'), findsOneWidget);
    });

    testWidgets('only a screen act offers Allow for this job; one it let through says so', (tester) async {
      final core = await open(tester);
      core.chats = [
        {...core.chats.first, 'status': 'waiting'},
      ];
      core.chatLines['s1'] = [said, asks];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await moving(tester);
      expect(find.byKey(const Key('allow-job-r1')), findsNothing);

      final r = ChatReader();
      for (final l in [
        line({
          'type': 'control_request',
          'request_id': 'r3',
          'request': {'subtype': 'can_use_tool', 'tool_name': 'mcp__jagnar__screen_act', 'input': {}},
        }),
        line({'type': 'jagnar_permission', 'request_id': 'r3', 'allow': true, 'auto': true, 'job': true}),
      ]) {
        r.add(l);
      }
      final a = r.items.whereType<Ask>().single;
      expect(a.job, isTrue);
      expect(a.byJob, isTrue);
      expect(a.allowed, isTrue);
    });

    testWidgets('with the risky check on, Allow asks for the fingerprint or PIN first', (tester) async {
      final check = FakeCheck();
      final lock = AppLock(Secrets(MemoryBackend()..items['lock:risky'] = 'on'), check: check);
      await lock.load();
      final core = await open(tester, lock: lock);
      core.chats = [
        {...core.chats.first, 'status': 'waiting'},
      ];
      core.chatLines['s1'] = [said, asks];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await moving(tester);

      check.answers.add(false);
      await tester.tap(find.byKey(const Key('allow-r1')));
      await moving(tester);
      expect(check.asked, ['Allow the agent to use Write']);
      expect(core.sent.where((c) => c.$1 == 'agent_respond'), isEmpty, reason: 'a failed check allows nothing');

      await tester.tap(find.byKey(const Key('allow-r1')));
      await moving(tester);
      expect(core.sent.last.$2, {'sessionId': 's1', 'requestId': 'r1', 'allow': true, 'remember': ''});

      await tester.tap(find.byKey(const Key('deny-r1')));
      await moving(tester);
      expect(check.asked, hasLength(2), reason: 'Deny needs no check');
    });

    testWidgets('a new chat starts with the picked model and mode, then is followed', (tester) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('new-chat')));
      await tester.pumpAndSettle();
      expect(find.text('Opus 5.5 · Edit automatically'), findsOneWidget, reason: 'the latest chat\'s');

      await tester.tap(find.byKey(const Key('chat-pick')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('model-claude-haiku-5-5')));
      await tester.pumpAndSettle();
      // The sheet's route builds it again when the screen changes.
      tester.view.viewInsets = const FakeViewPadding(bottom: 1);
      addTearDown(tester.view.resetViewInsets);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('mode-plan')));
      await tester.pumpAndSettle();
      expect(
        tester.widget<ChoiceChip>(find.byKey(const Key('model-claude-haiku-5-5'))).selected,
        isTrue,
        reason: 'picking a mode keeps the picked model',
      );
      await tester.tap(find.byKey(const Key('pick-done')));
      await tester.pumpAndSettle();
      expect(find.text('Haiku 5.5 · Plan'), findsOneWidget);

      core.chatLines['new1'] = [
        line({'type': 'jagnar_user', 'text': 'Hello there'}),
      ];
      await tester.enterText(find.byKey(const Key('chat-input')), 'Hello there');
      await tester.tap(find.byKey(const Key('chat-send')));
      await moving(tester);
      final s = starts(core).single;
      expect((s['sessionId'], s['model'], s['mode']), (null, 'claude-haiku-5-5', 'plan'));
      expect(s.containsKey('sessionId'), isFalse);
      expect(core.chatWatches.keys, contains('new1'));
      expect(find.text('Hello there'), findsOneWidget);
      expect(find.text('Hello'), findsOneWidget, reason: 'the title');
    });

    testWidgets('a refused message says why; a lost link is followed again when it is back', (tester) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      core.fail['agent_start'] = 'Needs sign-in (agent): Sign in to your Jagnar account to use the agent chat.';
      await tester.enterText(find.byKey(const Key('chat-input')), 'Hi');
      await tester.tap(find.byKey(const Key('chat-send')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('chat-error')), findsOneWidget);
      expect(find.text('Hi'), findsOneWidget, reason: 'the message stays to send again');

      final watches = core.calls.where((c) => c == 'm1 agent_watch').length;
      core.roads['m1']!.addError('The connection ended.');
      await tester.pump();
      expect(find.text('Reconnecting…'), findsOneWidget);
      await tester.pump(const Duration(seconds: 6));
      core.road('m1', 'direct');
      await tester.pumpAndSettle();
      expect(core.calls.where((c) => c == 'm1 agent_watch').length, watches + 1);
    });

    // PLAN-MULTI-RELAY 9.
    testWidgets('a lost link reconnects quietly; a message sent meanwhile goes once when it is back', (tester) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      // The watch ends with the link, in the core's words: no red line, only the quiet one.
      core.chatWatches['s1']!.addError('The connection to the master has ended.');
      core.roads['m1']!.addError('The connection ended.');
      await tester.pump();
      expect(find.byKey(const Key('chat-error')), findsNothing);
      expect(find.text('Reconnecting…'), findsOneWidget);
      final road = tester.widget<Text>(find.byKey(const Key('chat-road')));
      expect(road.style?.color, isNot(StatusColors.failed));
      // A message sent now waits, and says so.
      await tester.enterText(find.byKey(const Key('chat-input')), 'Still there?');
      await tester.tap(find.byKey(const Key('chat-send')));
      await tester.pump();
      expect(starts(core), isEmpty);
      expect(find.textContaining('your message goes when the connection is back'), findsOneWidget);
      await tester.pump(const Duration(seconds: 6));
      core.road('m1', 'relay');
      await tester.pumpAndSettle();
      expect([for (final a in starts(core)) a['prompt']], ['Still there?']);
      // Up and down again does not send it a second time.
      core.roads['m1']!.addError('The connection ended.');
      await tester.pump(const Duration(seconds: 6));
      core.road('m1', 'relay');
      await tester.pumpAndSettle();
      expect(starts(core).length, 1);
    });

    testWidgets('a link down for over a minute shows in red', (tester) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      core.roads['m1']!.addError('The connection ended.');
      // Every try fails (each new opening is refused at once).
      var seen = core.opened.length;
      for (var i = 0; i < 65; i++) {
        await tester.pump(const Duration(seconds: 1));
        if (core.opened.length > seen) {
          seen = core.opened.length;
          core.roads['m1']!.addError('The relay could not be reached.');
        }
      }
      await tester.pump();
      final road = tester.widget<Text>(find.byKey(const Key('chat-road')));
      expect(road.data, 'Not reachable: The relay could not be reached.');
      expect(road.style?.color, StatusColors.failed);
      // Back at the next try.
      await tester.pump(const Duration(minutes: 1));
      core.road('m1', 'relay');
      await tester.pumpAndSettle();
    });

    // PLAN-LIVE-VIEW step 4: a long chat opens with its newest part; the parts above are read when asked for.
    testWidgets('a long chat opens with its end and reads earlier parts; leaving it stops the watch', (tester) async {
      final core = await open(tester);
      core.chatLines['s1'] = [
        for (var i = 0; i < 700; i++)
          line({
            'type': 'assistant',
            'message': {
              'content': [
                {'type': 'text', 'text': 'Part $i'},
              ],
            },
          }),
      ];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      final watch = core.sent.lastWhere((c) => c.$1 == 'agent_watch').$2;
      expect(watch['limit'], 300);
      expect(watch['watchId'], isA<String>());
      expect(find.text('Part 699'), findsOneWidget);
      expect(core.sent.where((c) => c.$1 == 'agent_session_page'), isEmpty);

      // A line told live goes on the end, and stays there when earlier parts are read.
      core.chatEvent('s1', {
        'kind': 'line',
        'line': line({
          'type': 'assistant',
          'message': {
            'content': [
              {'type': 'text', 'text': 'Live one'},
            ],
          },
        }),
      });
      await tester.pumpAndSettle();
      expect(find.text('Live one'), findsOneWidget);
      // Scrolled to the top: the part above is read, then the one above that.
      Finder list() =>
          find.descendant(of: find.byKey(const Key('chat-items')), matching: find.byType(Scrollable)).first;
      Future<void> toTop() async {
        for (var i = 0; i < 40 && !tester.any(find.byKey(const Key('chat-top'))); i++) {
          await tester.drag(list(), const Offset(0, 3000));
          await tester.pump();
        }
        await tester.drag(list(), const Offset(0, 3000));
        await tester.pumpAndSettle();
      }

      List<Object?> befores() => [
        for (final c in core.sent)
          if (c.$1 == 'agent_session_page') c.$2['before'],
      ];
      await toTop();
      expect(befores().first, 400);
      for (var i = 0; i < 5 && tester.any(find.byKey(const Key('chat-top'))); i++) {
        await toTop();
      }
      expect(befores(), [400, 100], reason: 'each part is read once');
      await tester.scrollUntilVisible(find.text('Part 0'), 3000, scrollable: list());
      expect(find.byKey(const Key('chat-top')), findsNothing, reason: 'nothing is left above');
      await tester.scrollUntilVisible(find.text('Live one'), -3000, scrollable: list());
      expect(find.text('Part 699'), findsOneWidget);

      await tester.pageBack();
      await tester.pumpAndSettle();
      final stop = core.sent.lastWhere((c) => c.$1 == 'agent_unwatch').$2;
      expect((stop['sessionId'], stop['watchId']), ('s1', watch['watchId']));
    });

    // Step 58: the chat was handed over while the phone was away (no live event): opening it, the phone goes on in
    // the newer session the master names, never in the closed one.
    testWidgets('a chat handed over while the phone was away opens in its newer session', (tester) async {
      final core = await open(tester);
      final s2 = {...core.chats.first, 'id': 's2', 'continues_from': 's1'};
      core.continuedBy['s1'] = s2;
      core.chatLines['s2'] = [
        line({
          'type': 'assistant',
          'message': {
            'content': [
              {'type': 'text', 'text': 'Going on in the new one.'},
            ],
          },
        }),
      ];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      expect(find.text('Going on in the new one.'), findsOneWidget);
      expect(find.text('It starts the server.'), findsOneWidget, reason: 'the earlier part stays above');
      expect(core.sent.lastWhere((c) => c.$1 == 'agent_watch').$2['sessionId'], 's2');
      expect(core.sent.any((c) => c.$1 == 'agent_unwatch' && c.$2['sessionId'] == 's1'), isTrue);
    });

    // Step 58: a message the master sent on to the chat's newer session moves the phone there too.
    testWidgets('a message sent on to the newer session moves the chat there', (tester) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      final s2 = {...core.chats.first, 'id': 's2', 'continues_from': 's1'};
      core.startedOn = s2;
      await tester.enterText(find.byKey(const Key('chat-input')), 'Go on');
      await tester.tap(find.byKey(const Key('chat-send')));
      await tester.pumpAndSettle();
      final start = core.sent.lastWhere((c) => c.$1 == 'agent_start').$2;
      expect((start['sessionId'], start['via']), ('s1', 'phone'));
      expect(core.sent.lastWhere((c) => c.$1 == 'agent_watch').$2['sessionId'], 's2');
    });

    // Step 60: the master runs the handover; the phone shows its offer, what waits for the new session, and sends a
    // kept note's first message through the master.
    testWidgets('a handover the master offers, runs or keeps a note for shows on the phone', (tester) async {
      final core = await open(tester);
      core.handovers['s1'] = {'from': 's1', 'stage': 'offer', 'context': 160000};
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      expect(find.text('This chat is long. Hand it over to a new session?'), findsOneWidget);
      await tester.tap(find.byKey(const Key('chat-handover-now')));
      await tester.pumpAndSettle();
      final asked = core.sent.lastWhere((c) => c.$1 == 'agent_handover').$2;
      expect((asked['sessionId'], asked['noteOnly']), ('s1', false));

      core.chatEvent('s1', {
        'kind': 'handover',
        'handover': {
          'from': 's1',
          'stage': 'asking',
          'held': ['one', 'two'],
        },
      });
      await tester.pump();
      expect(find.text('Handing over to a new session · 2 messages wait for it'), findsOneWidget);

      core.chatEvent('s1', {'kind': 'handover', 'handover': null});
      await tester.pump();
      expect(find.byKey(const Key('chat-handover')), findsNothing);

      // "Not now" goes to the master and the bar goes.
      core.chatEvent('s1', {
        'kind': 'handover',
        'handover': {'from': 's1', 'stage': 'offer'},
      });
      await tester.pump();
      await tester.tap(find.byKey(const Key('chat-handover-not-now')));
      await tester.pumpAndSettle();
      expect(core.sent.last.$1, 'agent_handover_not_now');
      expect(find.byKey(const Key('chat-handover')), findsNothing);

      // A starred chat's kept note: the next message starts the new session from it, not in the old one.
      core.chatEvent('s1', {
        'kind': 'handover',
        'handover': {'from': 's1', 'stage': 'noted', 'note': 'Where we are.'},
      });
      await tester.pump();
      final before = starts(core).length;
      await tester.enterText(find.byKey(const Key('chat-input')), 'Go on');
      await tester.tap(find.byKey(const Key('chat-send')));
      await tester.pumpAndSettle();
      final note = core.sent.lastWhere((c) => c.$1 == 'agent_handover_note').$2;
      expect((note['sessionId'], note['note'], note['message']), ('s1', 'Where we are.', 'Go on'));
      expect(starts(core).length, before);

      // A failed handover says why.
      core.chatEvent('s1', {
        'kind': 'handover',
        'handover': {'from': 's1', 'stage': 'failed', 'error': 'No note came.'},
      });
      await tester.pump();
      expect(find.text('No note came.'), findsOneWidget);
    });

    // Owner report: a handover made a new chat; the phone stayed in the old one. A chat handed over is one chat.
    testWidgets('a chat handed over goes on in the same screen and is listed once', (tester) async {
      final core = await open(tester);
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      expect(find.text('It starts the server.'), findsOneWidget);

      // The window hands the chat over: the old session's watch hears the new session, which goes on from it.
      final s2 = {...core.chats.first, 'id': 's2', 'continues_from': 's1'};
      core.chats = [s2, core.chats.first];
      core.chatLines['s2'] = [
        line({
          'type': 'jagnar_user',
          'text': '$chatResumeMark It handed over at about 150k tokens of context.)\n\nHandover note\n\nThe goal.',
        }),
        line({
          'type': 'assistant',
          'message': {
            'content': [
              {'type': 'text', 'text': 'Going on from the note.'},
            ],
          },
        }),
      ];
      core.chatEvent('s1', {'kind': 'session', 'session': s2});
      await tester.pumpAndSettle();
      expect(find.text('Going on from the note.'), findsOneWidget);
      expect(find.text('It starts the server.'), findsOneWidget, reason: 'the earlier part stays above');
      expect(find.text('New session · context carried over'), findsOneWidget);
      expect(find.textContaining('Handover note'), findsNothing, reason: 'the note is not shown as a message');
      expect(core.sent.any((c) => c.$1 == 'agent_unwatch' && c.$2['sessionId'] == 's1'), isTrue);
      expect(core.sent.lastWhere((c) => c.$1 == 'agent_watch').$2['sessionId'], 's2');
      // New lines of the new session show here.
      core.chatEvent('s2', {
        'kind': 'line',
        'line': line({
          'type': 'assistant',
          'message': {
            'content': [
              {'type': 'text', 'text': 'Done now.'},
            ],
          },
        }),
      });
      await tester.pumpAndSettle();
      expect(find.text('Done now.'), findsOneWidget);

      // Back in the list: one chat, which opens the new session with the old one's end above it.
      await tester.pageBack();
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('chat-s1')), findsNothing);
      expect(find.byKey(const Key('chat-s2')), findsOneWidget);
      await tester.tap(find.byKey(const Key('chat-s2')));
      await tester.pumpAndSettle();
      expect(find.text('Going on from the note.'), findsOneWidget);
      expect(find.text('It starts the server.', skipOffstage: false), findsOneWidget);
      expect(core.sent.lastWhere((c) => c.$1 == 'agent_session_page').$2['sessionId'], 's1');
    });

    // Owner report: a reader scrolled up was pulled back to the end by every new line.
    testWidgets('a reader scrolled up stays put when a live line comes; one at the end follows it', (tester) async {
      final core = await open(tester);
      String text(String t) => line({
        'type': 'assistant',
        'message': {
          'content': [
            {'type': 'text', 'text': t},
          ],
        },
      });
      core.chatLines['s1'] = [for (var i = 0; i < 200; i++) text('Part $i')];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      Finder list() =>
          find.descendant(of: find.byKey(const Key('chat-items')), matching: find.byType(Scrollable)).first;
      ScrollPosition pos() => tester.state<ScrollableState>(list()).position;

      // At the end: a live line is followed.
      core.chatEvent('s1', {'kind': 'line', 'line': text('Live A')});
      await tester.pumpAndSettle();
      expect(find.text('Live A'), findsOneWidget);
      expect(pos().pixels, pos().minScrollExtent);

      // Scrolled up to read: a live line does not pull the view back.
      await tester.scrollUntilVisible(find.text('Part 150'), 300, scrollable: list());
      await tester.pumpAndSettle();
      final at = pos().pixels;
      core.chatEvent('s1', {'kind': 'line', 'line': text('Live B')});
      await tester.pumpAndSettle();
      expect(find.text('Part 150'), findsOneWidget, reason: 'the part being read stays in view');
      expect(find.text('Live B'), findsNothing, reason: 'the view was not pulled to the end');
      expect(pos().pixels, greaterThanOrEqualTo(at));
    });

    testWidgets('a chat followed again after a lost link reads only what came while it was down', (tester) async {
      final core = await open(tester);
      core.chatLines['s1'] = [
        for (var i = 0; i < 400; i++) line({'type': 'jagnar_user', 'text': 'Line $i'}),
      ];
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      // A live line (stored) and live text as it is written (not stored) come before the link drops.
      core.chatEvent('s1', {
        'kind': 'line',
        'line': line({'type': 'jagnar_user', 'text': 'Live one'}),
      });
      core.chatEvent('s1', {'kind': 'line', 'line': delta('Typing')});
      await tester.pump();
      core.chatLines['s1']!.add(line({'type': 'jagnar_user', 'text': 'Live one'}));
      core.roads['m1']!.addError('The connection ended.');
      await tester.pump(const Duration(seconds: 6));
      core.chatLines['s1']!.add(line({'type': 'jagnar_user', 'text': 'While away'}));
      core.road('m1', 'direct');
      await tester.pumpAndSettle();
      // PLAN-MULTI-RELAY 9: from the line after the last one the screen has (401 stored), not the part's start.
      expect(core.sent.lastWhere((c) => c.$1 == 'agent_watch').$2['from'], 401);
      expect(find.text('Live one', skipOffstage: false), findsOneWidget, reason: 'not read twice');
      expect(find.text('While away'), findsOneWidget);
      expect(find.text('Line 399', skipOffstage: false), findsOneWidget);
    });

    testWidgets('a master from before parts gives the whole chat', (tester) async {
      final core = await open(tester);
      core.wholeChats = true;
      await tester.tap(find.byKey(const Key('chat-s1')));
      await tester.pumpAndSettle();
      expect(find.text('It starts the server.'), findsOneWidget);
      expect(find.byKey(const Key('chat-earlier'), skipOffstage: false), findsNothing);
    });
  });
}
