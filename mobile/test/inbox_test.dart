import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/inbox.dart';
import 'package:jagnar/src/inbox_screen.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show FakeCore;
import 'secrets_test.dart' show fakeMachine, readFake;

final _now = DateTime.now().millisecondsSinceEpoch;

Map<String, Object?> item(
  String id, {
  String type = 'info',
  String kind = 'run',
  String? title,
  String status = 'open',
  int minutesAgo = 0,
  bool read = false,
  Map<String, Object?>? form,
  Map<String, Object?>? source,
  String? key,
}) => {
  'id': id,
  'at': _now - minutesAgo * 60000,
  'type': type,
  'kind': kind,
  'title': title ?? 'Item $id',
  'text': 'Text of $id',
  'read': read,
  'key': ?key,
  'form': ?form,
  'source': ?source,
  'status': status,
};

Map<String, Object?> question(String id, {int minutesAgo = 0, bool secret = false, String? key}) => item(
  id,
  type: 'answer',
  title: 'Step $id needs you',
  minutesAgo: minutesAgo,
  key: key,
  source: {'kind': 'hold', 'projectId': 'p1'},
  form: {
    'choices': [
      {'id': 'continue', 'label': 'Done, go on'},
      {'id': 'skip', 'label': 'Skip this step'},
    ],
    'text': 'Tell the run what you did',
    'secret': secret,
    'card': {
      'headline': 'The DNS record must be added by hand',
      'happened': 'The step could not reach the DNS panel.',
      'whyYou': 'Only you can sign in there.',
      'wanted': 'Add this record:',
      'snippet': {'text': 'TXT _check 123'},
    },
  },
);

void main() {
  test('agoText', () {
    final now = DateTime(2026, 12, 6, 12);
    int ago(Duration d) => now.subtract(d).millisecondsSinceEpoch;
    expect(agoText(ago(const Duration(seconds: 20)), now), 'just now');
    expect(agoText(ago(const Duration(minutes: 5)), now), '5 min ago');
    expect(agoText(ago(const Duration(hours: 3)), now), '3 h ago');
    expect(agoText(ago(const Duration(days: 2)), now), '2 d ago');
  });

  test('an item and its form read from the master', () {
    final i = InboxItem.fromJson('m1', question('q1'));
    expect(i.isOpenQuestion, isTrue);
    expect(i.form!.choices.map((c) => c.id), ['continue', 'skip']);
    expect(i.form!.placeholder, 'Tell the run what you did');
    expect(i.form!.card!.snippet, 'TXT _check 123');
    final review = InboxItem.fromJson('m1', item('r1', type: 'answer', source: {'kind': 'review'}));
    expect(review.isOpenQuestion, isFalse);
    expect(review.isOpenReview, isTrue);
  });

  group('Inbox tab', () {
    Future<FakeCore> open(WidgetTester tester, {Map<String, List<Map<String, Object?>>>? items}) async {
      final core = FakeCore();
      core.inboxItems.addAll(items ?? {});
      final secrets = Secrets(MemoryBackend());
      final machines = Machines(secrets, read: readFake);
      await machines.keep(fakeMachine('m1', 'Office Mac'));
      await machines.keep(fakeMachine('m2', 'Laptop'));
      await tester.pumpWidget(
        JagnarApp(coreVersion: '9.9.9', account: Account(secrets), machines: machines, links: core.links()),
      );
      core.road('m1', 'relay');
      core.road('m2', 'direct');
      await tester.pump();
      await tester.tap(find.text('Inbox'));
      await tester.pumpAndSettle();
      return core;
    }

    Finder badge() => find.byKey(const Key('inbox-badge'));

    testWidgets('lists every computer\'s items in sections, the questions counted on the tab', (tester) async {
      final core = await open(
        tester,
        items: {
          'm1': [question('q1', minutesAgo: 5), item('i1', title: 'Run finished', minutesAgo: 60 * 3, read: true)],
          'm2': [
            question('q2', minutesAgo: 1),
            item('r1', type: 'answer', title: 'Review the changes', source: {'kind': 'review'}),
          ],
        },
      );
      expect(core.calls, containsAll(['m1 inbox_watch', 'm2 inbox_watch']));
      expect(find.text('Needs your answer'), findsOneWidget);
      expect(find.text('To look at'), findsOneWidget);
      expect(find.text('Earlier'), findsOneWidget);
      // Newest first within a section.
      final q2 = tester.getTopLeft(find.byKey(const Key('inbox-q2'))).dy;
      final q1 = tester.getTopLeft(find.byKey(const Key('inbox-q1'))).dy;
      expect(q2, lessThan(q1));
      expect(find.text('Office Mac · 5 min ago'), findsOneWidget);
      expect(find.text('Office Mac · 3 h ago'), findsOneWidget);
      expect(find.text('2'), findsOneWidget, reason: 'the badge counts the two questions');
      expect(badge(), findsOneWidget);
    });

    testWidgets('an empty Inbox says nothing needs the owner, with no badge', (tester) async {
      await open(tester);
      expect(find.text('Nothing needs you'), findsOneWidget);
      expect(badge(), findsNothing);
    });

    testWidgets('a question is answered in words, by the phone, and closes', (tester) async {
      final core = await open(
        tester,
        items: {
          'm1': [question('q1')],
        },
      );
      await tester.tap(find.byKey(const Key('inbox-q1')));
      await tester.pumpAndSettle();
      expect(find.text('The DNS record must be added by hand'), findsOneWidget);
      expect(find.text('Only you can sign in there.'), findsOneWidget);
      expect(find.text('TXT _check 123'), findsOneWidget);
      expect(core.calls, isNot(contains('m1 inbox_mark_read')), reason: 'an open question stays unread');
      // Before any words, the quick answers are the buttons.
      expect(find.byKey(const Key('inbox-send')), findsNothing);
      await tester.enterText(find.byKey(const Key('inbox-text')), 'Added it in the panel');
      await tester.pump();
      expect(find.byKey(const Key('choice-continue')), findsNothing, reason: 'Send answer takes the first choice');
      await tester.tap(find.byKey(const Key('inbox-send')));
      await tester.pumpAndSettle();
      final (cmd, args) = core.sent.lastWhere((c) => c.$1 == 'inbox_answer');
      expect(cmd, 'inbox_answer');
      expect(args, {
        'id': 'q1',
        'answer': {'choice': 'continue', 'text': 'Added it in the panel'},
        'by': 'phone',
      });
      expect(find.text('Answer sent.'), findsOneWidget);
      expect(find.text('Needs your answer'), findsNothing);
      expect(badge(), findsNothing);
      expect(find.text('Office Mac · just now · answered'), findsOneWidget);
    });

    testWidgets('a quick answer is one tap; the answered item shows who answered', (tester) async {
      final core = await open(
        tester,
        items: {
          'm1': [question('q1')],
        },
      );
      await tester.tap(find.byKey(const Key('inbox-q1')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('choice-skip')));
      await tester.pumpAndSettle();
      expect(core.sent.lastWhere((c) => c.$1 == 'inbox_answer').$2['answer'], {'choice': 'skip'});
      await tester.tap(find.byKey(const Key('inbox-q1')));
      await tester.pumpAndSettle();
      expect(find.text('Answered on a phone'), findsOneWidget);
      expect(find.byKey(const Key('inbox-text')), findsNothing);
      expect(find.byKey(const Key('inbox-remove')), findsOneWidget);
    });

    testWidgets('a question answered elsewhere first says so', (tester) async {
      final core = await open(
        tester,
        items: {
          'm1': [question('q1')],
        },
      );
      core.inboxAnswer = (_) => null;
      await tester.tap(find.byKey(const Key('inbox-q1')));
      await tester.pumpAndSettle();
      // Meanwhile a window answered it.
      core.inboxItems['m1'] = [
        {
          ...question('q1'),
          'status': 'answered',
          'answeredBy': 'main',
          'answer': {'choice': 'continue'},
        },
      ];
      await tester.tap(find.byKey(const Key('choice-continue')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('inbox-late')), findsOneWidget);
      expect(find.text('Answered on a computer'), findsOneWidget);
      expect(core.calls, contains('m1 inbox_list'));
    });

    testWidgets('a secret question is typed on the computer only', (tester) async {
      final core = await open(
        tester,
        items: {
          'm1': [question('q1', secret: true)],
        },
      );
      await tester.tap(find.byKey(const Key('inbox-q1')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('inbox-secret')), findsOneWidget);
      expect(find.byKey(const Key('inbox-text')), findsNothing);
      expect(find.byKey(const Key('choice-continue')), findsNothing);
      expect(core.sent.where((c) => c.$1 == 'inbox_answer'), isEmpty);
    });

    testWidgets('a computer that cannot be reached keeps its items, offline and not answered', (tester) async {
      final core = await open(
        tester,
        items: {
          'm1': [question('q1')],
        },
      );
      core.road('m1', 'closed');
      await tester.pump();
      expect(find.text('Office Mac · just now · offline'), findsOneWidget);
      await tester.tap(find.byKey(const Key('inbox-q1')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('inbox-offline')), findsOneWidget);
      expect(find.byKey(const Key('inbox-text')), findsNothing);
      // The link comes back: the Inbox is followed again and the form returns.
      await tester.pump(const Duration(seconds: 5));
      core.road('m1', 'relay');
      await tester.pumpAndSettle();
      expect(core.calls.where((c) => c == 'm1 inbox_watch').length, 2);
      expect(find.byKey(const Key('inbox-text')), findsOneWidget);
    });

    testWidgets('the master\'s changes show at once; a keyed item replaces the older', (tester) async {
      final core = await open(tester);
      expect(badge(), findsNothing);
      core.inboxChange('m1', question('q1', key: 'hold:p1:3'));
      await tester.pump();
      expect(find.text('Step q1 needs you'), findsOneWidget);
      expect(find.text('1'), findsOneWidget);
      // The same question asked again under a new id: one item, not two.
      core.inboxChange('m1', {...question('q9', key: 'hold:p1:3')});
      await tester.pump();
      expect(find.text('Step q1 needs you'), findsNothing);
      expect(find.text('Step q9 needs you'), findsOneWidget);
      // A change without an item: the list is read again.
      core.inboxItems['m2'] = [item('i2', title: 'Laptop note')];
      core.inboxChange('m2', null);
      await tester.pumpAndSettle();
      expect(core.calls, contains('m2 inbox_list'));
      expect(find.text('Laptop note'), findsOneWidget);
    });

    testWidgets('an item is read when opened and can be removed', (tester) async {
      final core = await open(
        tester,
        items: {
          'm2': [item('i1', title: 'Run finished')],
        },
      );
      await tester.tap(find.byKey(const Key('inbox-i1')));
      await tester.pumpAndSettle();
      expect(core.sent.where((c) => c.$1 == 'inbox_mark_read').single.$2, {'id': 'i1'});
      await tester.tap(find.byKey(const Key('inbox-remove')));
      await tester.pumpAndSettle();
      expect(core.sent.where((c) => c.$1 == 'inbox_remove').single.$2, {'id': 'i1'});
      expect(find.text('Run finished'), findsNothing);
      expect(find.text('Nothing needs you'), findsOneWidget);
    });
  });
}
