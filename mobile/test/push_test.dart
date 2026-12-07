import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/inbox_screen.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/push.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';

import 'inbox_test.dart' show question;
import 'links_test.dart' show FakeCore;
import 'secrets_test.dart' show fakeMachine, readFake;

/// Firebase as the tests drive it: a token at start, later tokens and taps on demand.
class FakePush implements PushBackend {
  FakePush({this.first = 'tok-a', this.opened});
  final String? first;
  final PushTap? opened;
  final tokenCtl = StreamController<String>.broadcast(sync: true);
  final tapCtl = StreamController<PushTap>.broadcast(sync: true);

  @override
  Future<String?> start() async => first;
  @override
  Stream<String> get tokenChanges => tokenCtl.stream;
  @override
  Stream<PushTap> get taps => tapCtl.stream;
  @override
  Future<PushTap?> openedWith() async => opened;
}

void main() {
  test('a push\'s data reads as its computer and item; anything else is not Jagnar\'s', () {
    final t = PushTap.fromData({'master': 'm1', 'item': 'q1'})!;
    expect((t.machine, t.item), ('m1', 'q1'));
    expect(PushTap.fromData({'master': 'm1'})!.item, '');
    expect(PushTap.fromData({'item': 'q1'}), isNull);
    expect(PushTap.fromData({'master': ''}), isNull);
    expect(PushTap.fromData({'master': 3}), isNull);
  });

  test('a build with no Firebase settings has no pushes', () async {
    expect(buildOptions(), isNull);
    final p = Push(FirebasePush(null));
    await p.start();
    expect(p.token, '');
  });

  test('each computer gets the token once its link is up, and a new token goes to all that are up', () async {
    final core = FakeCore();
    final links = core.links();
    links.setPushToken('tok-a');
    links.connect(fakeMachine('m1', 'Office Mac'));
    links.connect(fakeMachine('m2', 'Laptop'));
    expect(core.tokens, isEmpty, reason: 'nothing is up yet');
    core.road('m1', 'relay');
    await Future<void>.delayed(Duration.zero);
    expect(core.tokens, [('m1', 'tok-a')]);
    // The home network taken: the same link, nothing given again.
    core.road('m1', 'direct');
    await Future<void>.delayed(Duration.zero);
    expect(core.tokens, [('m1', 'tok-a')]);
    links.setPushToken('tok-b');
    await Future<void>.delayed(Duration.zero);
    expect(core.tokens, [('m1', 'tok-a'), ('m1', 'tok-b')], reason: 'm2 is not up');
    core.road('m2', 'relay');
    await Future<void>.delayed(Duration.zero);
    expect(core.tokens.last, ('m2', 'tok-b'));
    // A link lost and up again gives it again (the computer may have been reinstalled meanwhile).
    core.road('m1', 'closed');
    links.connect(fakeMachine('m1', 'Office Mac'));
    core.road('m1', 'relay');
    await Future<void>.delayed(Duration.zero);
    expect(core.tokens.last, ('m1', 'tok-b'));
    links.dispose();
  });

  group('a tapped push', () {
    Future<(FakeCore, FakePush)> open(WidgetTester tester, {PushTap? opened}) async {
      final core = FakeCore();
      core.inboxItems['m1'] = [question('q1')];
      final secrets = Secrets(MemoryBackend());
      final machines = Machines(secrets, read: readFake);
      await machines.keep(fakeMachine('m1', 'Office Mac'));
      final backend = FakePush(opened: opened);
      final push = Push(backend);
      await tester.pumpWidget(
        JagnarApp(coreVersion: '9.9.9', account: Account(secrets), machines: machines, links: core.links(), push: push),
      );
      core.road('m1', 'relay');
      await tester.pump();
      await push.start();
      await tester.pumpAndSettle();
      return (core, backend);
    }

    testWidgets('gives the token to the computer and opens the Inbox at the item', (tester) async {
      final (core, backend) = await open(tester);
      expect(core.tokens, [('m1', 'tok-a')]);
      backend.tapCtl.add(const PushTap('m1', 'q1'));
      await tester.pumpAndSettle();
      expect(find.byType(InboxItemScreen), findsOneWidget);
      expect(find.text('The DNS record must be added by hand'), findsOneWidget);
    });

    testWidgets('waits for an item still coming over the link', (tester) async {
      final (core, backend) = await open(tester);
      backend.tapCtl.add(const PushTap('m1', 'q9'));
      await tester.pumpAndSettle();
      expect(find.byType(InboxItemScreen), findsNothing);
      expect(find.text('Needs your answer'), findsOneWidget, reason: 'the Inbox tab is shown meanwhile');
      core.inboxChange('m1', question('q9'));
      await tester.pumpAndSettle();
      expect(find.byType(InboxItemScreen), findsOneWidget);
      expect(find.text('Step q9 needs you'), findsWidgets);
    });

    testWidgets('an item that never comes leaves the Inbox open after a while', (tester) async {
      final (_, backend) = await open(tester);
      backend.tapCtl.add(const PushTap('m1', 'gone'));
      await tester.pump(const Duration(seconds: 21));
      await tester.pumpAndSettle();
      expect(find.byType(InboxItemScreen), findsNothing);
      expect(find.text('Needs your answer'), findsOneWidget);
    });

    testWidgets('the tap that opened the app from closed opens its item', (tester) async {
      await open(tester, opened: const PushTap('m1', 'q1'));
      expect(find.byType(InboxItemScreen), findsOneWidget);
    });
  });
}
