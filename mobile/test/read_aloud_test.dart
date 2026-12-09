import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/src/chat.dart';
import 'package:jagnar/src/read_aloud.dart';
import 'package:material_ui/material_ui.dart';

class FakeSpeaker implements Speaker {
  final said = <String>[];
  Completer<void>? saying;
  int stops = 0;
  @override
  Future<void> say(String text) {
    said.add(text);
    saying = Completer();
    return saying!.future;
  }

  @override
  Future<void> stop() async {
    stops++;
    saying?.complete();
  }
}

void main() {
  group('read aloud (step 56)', () {
    test('plain words: code blocks skipped, marks left out, links by their words', () {
      const md =
          '## The fix\n\n- [x] **Bold** and _soft_ words\n1. See [the docs](https://e.com/d) or https://e.com\n\n'
          '```dart\nprint(1);\n```\n\n> quoted `snake_case`\n\n| a | b |\n|---|---|\n| 1 | 2 |';
      expect(
        speakable(md),
        'The fix\n\nBold and soft words\nSee the docs or a link\n\nCode block skipped.\n\nquoted snake_case\n\n'
        'a, b\n\n1, 2',
      );
      expect(speakable('Start:\n```\nnever closed'), 'Start:\n\nCode block skipped.');
    });

    test('the last answer is the agent\'s words after the last message', () {
      final items = <ChatItem>[
        const Said('first'),
        const Answer('old'),
        const Said('second'),
        const Answer('Looking.'),
        const ToolUse('t', 'Read', 'a.txt'),
        const Answer('Found it.'),
      ];
      expect(lastAnswer(items), 'Looking.\n\nFound it.');
      expect(lastAnswer([const Said('hi')]), '');
    });

    test('long text goes in parts by paragraph, then sentence', () {
      expect(speechParts('One.\n\nTwo.'), ['One.', 'Two.']);
      expect(speechParts('First one here. Second one is here. Third.', max: 20), [
        'First one here.',
        'Second one is here.',
        'Third.',
      ]);
    });

    testWidgets('the speaker reads part after part; pressed again it stops', (tester) async {
      final speaker = FakeSpeaker();
      final read = ReadAloud(speaker);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ReadAloudButton(read: read, answer: '# Done\n\nAll **good**.'),
          ),
        ),
      );
      await tester.tap(find.byKey(const Key('chat-read-aloud')));
      await tester.pump();
      expect(speaker.said, ['Done']);
      expect(find.byTooltip('Stop reading'), findsOneWidget);
      speaker.saying!.complete();
      await tester.pump();
      expect(speaker.said, ['Done', 'All good.']);

      await tester.tap(find.byKey(const Key('chat-read-aloud')));
      await tester.pump();
      expect(speaker.stops, 1);
      expect(read.speaking, isFalse);
      expect(find.byTooltip('Read the last answer aloud'), findsOneWidget);
      expect(speaker.said, hasLength(2), reason: 'nothing more after the stop');

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ReadAloudButton(read: read, answer: ''),
          ),
        ),
      );
      expect(tester.widget<IconButton>(find.byKey(const Key('chat-read-aloud'))).onPressed, isNull);
    });
  });
}
