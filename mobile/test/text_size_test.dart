import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/text_size.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  test('steps one size at a time, stops at the ends, reads kept values', () {
    expect(stepChatTextSize(1.0, 1), 1.1);
    expect(stepChatTextSize(1.0, -1), 0.9);
    expect(stepChatTextSize(chatTextSizes.first, -1), chatTextSizes.first);
    expect(stepChatTextSize(chatTextSizes.last, 1), chatTextSizes.last);
    expect(readChatTextSize('1.18'), 1.2);
    expect(readChatTextSize(null), 1.0);
    expect(readChatTextSize('big'), 1.0);
  });

  test('is kept by this phone and read back on the next start', () async {
    final store = MemoryBackend();
    final size = ChatTextSize(Secrets(store));
    await size.load();
    expect(size.value, 1.0);
    await size.step(1);
    await size.step(1);
    expect(store.items['pref:chatTextSize'], '1.2');
    final again = ChatTextSize(Secrets(store));
    await again.load();
    expect(again.value, 1.2);
  });

  testWidgets('− / + change only the text inside the chat, on top of the phone\'s own size', (tester) async {
    final size = ChatTextSize(Secrets(MemoryBackend()));
    await tester.pumpWidget(
      MaterialApp(
        home: MediaQuery(
          data: const MediaQueryData(textScaler: TextScaler.linear(1.5)),
          child: Scaffold(
            body: Column(
              children: [
                ChatTextScaled(
                  size: size,
                  child: const Text('in the chat', key: Key('inside')),
                ),
                const Text('outside', key: Key('outside')),
                ChatTextSizeButtons(size: size),
              ],
            ),
          ),
        ),
      ),
    );
    double scale(String k) => MediaQuery.textScalerOf(tester.element(find.byKey(Key(k)))).scale(1);
    expect(scale('inside'), 1.5);
    await tester.tap(find.byKey(const Key('chat-text-bigger')));
    await tester.pump();
    expect(scale('inside'), closeTo(1.65, 1e-9));
    expect(scale('outside'), 1.5);
    for (var i = 0; i < 10; i++) {
      await tester.tap(find.byKey(const Key('chat-text-smaller')), warnIfMissed: false);
      await tester.pump();
    }
    expect(size.smallest, isTrue);
    expect(tester.widget<IconButton>(find.byKey(const Key('chat-text-smaller'))).onPressed, isNull);
    expect(scale('inside'), closeTo(1.2, 1e-9));
  });
}
