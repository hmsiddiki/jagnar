// Step 54: the chat's own text size (the − / + at the chat's top-right corner). It changes only the chat's words and is
// kept by this phone (`pref:chatTextSize`), never sent to a computer, so each screen keeps its own size.

import 'package:material_ui/material_ui.dart';

import 'secrets.dart';

/// The sizes − / + step through, as a scale of the chat's normal size (the same as the desktop's).
const chatTextSizes = [0.8, 0.9, 1.0, 1.1, 1.2, 1.35, 1.5, 1.75];
const _key = '${prefPrefix}chatTextSize';

/// The size nearest to a kept value; anything unreadable is the normal size.
double readChatTextSize(String? raw) {
  final n = double.tryParse(raw ?? '');
  if (n == null || !n.isFinite) return 1.0;
  return chatTextSizes.reduce((best, s) => (s - n).abs() < (best - n).abs() ? s : best);
}

/// One step smaller (dir -1) or bigger (dir +1), staying within the sizes.
double stepChatTextSize(double current, int dir) {
  final i = chatTextSizes.indexOf(readChatTextSize('$current'));
  return chatTextSizes[(i + dir).clamp(0, chatTextSizes.length - 1)];
}

/// The chat's text size on this phone. [instance] is the app's; tests hand in their own.
class ChatTextSize extends ChangeNotifier {
  ChatTextSize([this._secrets]);
  final Secrets? _secrets;
  static ChatTextSize instance = ChatTextSize();

  double value = 1.0;
  bool get smallest => value == chatTextSizes.first;
  bool get biggest => value == chatTextSizes.last;

  Future<void> load() async {
    value = readChatTextSize(await _secrets?.read(_key));
    notifyListeners();
  }

  Future<void> step(int dir) async {
    final next = stepChatTextSize(value, dir);
    if (next == value) return;
    value = next;
    notifyListeners();
    await _secrets?.write(_key, '$next');
  }
}

/// The floating − / + for the chat's text size.
class ChatTextSizeButtons extends StatelessWidget {
  const ChatTextSizeButtons({super.key, required this.size});
  final ChatTextSize size;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    Widget button(Key key, IconData icon, String tip, bool off, int dir) => IconButton.filledTonal(
      key: key,
      tooltip: tip,
      iconSize: 16,
      visualDensity: VisualDensity.compact,
      constraints: const BoxConstraints.tightFor(width: 32, height: 32),
      padding: EdgeInsets.zero,
      onPressed: off ? null : () => size.step(dir),
      icon: Icon(icon),
    );
    return ListenableBuilder(
      listenable: size,
      builder: (context, _) => Opacity(
        opacity: 0.85,
        child: Material(
          color: c.surface.withValues(alpha: 0.6),
          borderRadius: BorderRadius.circular(18),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              button(const Key('chat-text-smaller'), Icons.remove, 'Smaller chat text', size.smallest, -1),
              button(const Key('chat-text-bigger'), Icons.add, 'Bigger chat text', size.biggest, 1),
            ],
          ),
        ),
      ),
    );
  }
}

/// [child] with its text scaled by the chat's size (on top of the phone's own text size).
class ChatTextScaled extends StatelessWidget {
  const ChatTextScaled({super.key, required this.size, required this.child});
  final ChatTextSize size;
  final Widget child;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: size,
    builder: (context, child) {
      final mq = MediaQuery.of(context);
      return MediaQuery(
        data: mq.copyWith(textScaler: TextScaler.linear(mq.textScaler.scale(1) * size.value)),
        child: child!,
      );
    },
    child: child,
  );
}
