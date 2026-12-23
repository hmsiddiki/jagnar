import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/src/links.dart';
import 'package:jagnar/src/projects.dart';
import 'package:material_ui/material_ui.dart';

import 'secrets_test.dart' show fakeMachine;

/// PLAN-ACCOUNT-DEVICES 18: a guarded computer answers "code needed" until the phone sends the code from the
/// authenticator app over the sealed link (guard_code); a wrong code says so and keeps the box, a right one opens it.
void main() {
  testWidgets('a guarded computer opens with the right code only', (tester) async {
    final roads = StreamController<String>();
    final sent = <String>[];
    var passed = false;
    final links = Links(
      open: (_) => roads.stream,
      close: (_) {},
      giveToken: (_, _) async {},
      watch: (_, _, _) => const Stream.empty(),
      call: (id, cmd, args) async {
        sent.add(cmd);
        if (cmd == 'guard_code') {
          final code = (jsonDecode(args) as Map)['code'];
          if (code != '123456') throw 'guard: code needed: The code is not right (or was used already).';
          passed = true;
          return jsonEncode({'open': true});
        }
        if (!passed) throw 'guard: code needed: this machine asks for the code from your authenticator app.';
        if (cmd == 'projects_list') {
          return jsonEncode([
            {'id': 'p1', 'name': 'Shop', 'path': '/srv/shop'},
          ]);
        }
        return 'null';
      },
    );
    final m = fakeMachine('z1', 'Zorin');
    links.connect(m);
    await tester.pumpWidget(
      MaterialApp(
        home: ProjectsScreen(machine: m, links: links),
      ),
    );
    roads.add('relay');
    await tester.pumpAndSettle();

    expect(find.text('This computer asks for your code'), findsOneWidget);
    expect(find.textContaining('authenticator app'), findsOneWidget);
    // Not a whole code: the Open button waits.
    await tester.enterText(find.byKey(const Key('guard-code')), '12345');
    await tester.pump();
    expect(tester.widget<FilledButton>(find.byKey(const Key('guard-open'))).onPressed, isNull);

    await tester.enterText(find.byKey(const Key('guard-code')), '654321');
    await tester.pump();
    await tester.tap(find.byKey(const Key('guard-open')));
    await tester.pumpAndSettle();
    expect(find.textContaining('not right'), findsOneWidget);
    expect(find.text('Shop'), findsNothing);

    await tester.enterText(find.byKey(const Key('guard-code')), '123 456');
    await tester.pump();
    await tester.tap(find.byKey(const Key('guard-open')));
    await tester.pumpAndSettle();
    expect(find.text('Shop'), findsOneWidget);
    expect(links.codeNeeded('z1'), isNull);
    expect(sent.where((c) => c == 'guard_code').length, 2);
    links.dispose();
    unawaited(roads.close());
  });

  test('the reason shows without the core marker', () {
    expect(guardWhy('guard: code needed: The code is not right.'), 'The code is not right.');
    expect(guardWhy('guard: code needed'), contains('authenticator app'));
  });
}
