// Step 56: the chat's speaker (beside − / +) reads the last answer aloud with the phone's own speech, in plain words:
// Markdown marks left out, code blocks said as "code block skipped", links by their words. Pressed again it stops.
// The same rules as the desktop's (src/lib/agent/speakable.ts).

import 'package:flutter_tts/flutter_tts.dart';
import 'package:material_ui/material_ui.dart';

import 'chat.dart';

/// The agent's last answer: its words after the last message sent to it.
String lastAnswer(List<ChatItem> items) {
  final from = items.lastIndexWhere((i) => i is Said) + 1;
  return [
    for (final i in items.skip(from))
      if (i is Answer) i.text,
  ].join('\n\n');
}

/// Markdown as words a speech voice can read.
String speakable(String md) {
  var s = md.replaceAll(RegExp(r'\r\n?'), '\n');
  String re(String pattern, String Function(Match) to) => s = s.replaceAllMapped(RegExp(pattern, multiLine: true), to);
  re(r'^ {0,3}(```|~~~)[^\n]*\n[\s\S]*?(?:^ {0,3}\1[^\n]*$|(?![\s\S]))', (_) => '\nCode block skipped.\n');
  re(r'!\[([^\]]*)\]\([^)]*\)', (m) => m[1]!.isEmpty ? 'A picture.' : 'Picture: ${m[1]}.');
  re(r'\[([^\]]+)\]\([^)]*\)', (m) => m[1]!);
  re(r'<?https?://[^\s>)]+>?', (_) => 'a link');
  re(r'`([^`\n]+)`', (m) => m[1]!);
  re(r'^ {0,3}#{1,6}[ \t]+', (_) => '');
  re(r'^ {0,3}>[ \t]?', (_) => '');
  re(r'^[ \t]*(?:[-*+]|\d+[.)])[ \t]+(?:\[[ xX]\][ \t]+)?', (_) => '');
  re(r'^ {0,3}(?:[-*_][ \t]*){3,}$', (_) => '');
  re(r'^[ \t]*\|?(?:[ \t]*:?-{2,}:?[ \t]*\|)+[ \t]*:?-*:?[ \t]*\|?[ \t]*$', (_) => '');
  re(r'^[ \t]*\|(.*)\|[ \t]*$', (m) => m[1]!.split('|').map((c) => c.trim()).join(', '));
  re(r'(\*\*|__)(.+?)\1', (m) => m[2]!);
  re(r'(^|[^\w*])[*_]([^*_\n]+)[*_](?=[^\w*]|$)', (m) => '${m[1]}${m[2]}');
  re(r'~~(.+?)~~', (m) => m[1]!);
  re(r'\n{3,}', (_) => '\n\n');
  return s.trim();
}

/// Text in parts the speech engine reads whole: by paragraph, long ones by sentence.
List<String> speechParts(String text, {int max = 400}) {
  final out = <String>[];
  for (final para in text.split(RegExp(r'\n\s*\n'))) {
    final p = para.replaceAll(RegExp(r'\s+'), ' ').trim();
    if (p.isEmpty) continue;
    if (p.length <= max) {
      out.add(p);
      continue;
    }
    var cur = '';
    for (final m in RegExp(r'[^.!?]+[.!?]*\s*').allMatches(p)) {
      final sentence = m[0]!;
      if (cur.isNotEmpty && (cur + sentence).length > max) {
        out.add(cur.trim());
        cur = '';
      }
      cur += sentence;
    }
    if (cur.trim().isNotEmpty) out.add(cur.trim());
  }
  return out;
}

/// Says one part and returns when it was said (or stopped); tests hand in their own.
abstract class Speaker {
  Future<void> say(String text);
  Future<void> stop();
}

/// The phone's own speech engine, made on the first word said (a chat that is never read aloud never starts it).
class PhoneSpeaker implements Speaker {
  FlutterTts? _tts;
  @override
  Future<void> say(String text) async {
    final tts = _tts ??= FlutterTts();
    await tts.awaitSpeakCompletion(true);
    await tts.speak(text);
  }

  @override
  Future<void> stop() async => await _tts?.stop();
}

/// Reading the last answer aloud, or not. [instance] is the app's.
class ReadAloud extends ChangeNotifier {
  ReadAloud(this._speaker);
  final Speaker _speaker;
  static ReadAloud? _app;
  static ReadAloud get instance => _app ??= ReadAloud(PhoneSpeaker());
  static set instance(ReadAloud r) => _app = r;

  bool speaking = false;
  int _run = 0;

  /// Reads [markdown] aloud, or stops when it is reading.
  Future<void> toggle(String markdown) async {
    if (speaking) return stop();
    final parts = speechParts(speakable(markdown));
    if (parts.isEmpty) return;
    final run = ++_run;
    speaking = true;
    notifyListeners();
    try {
      for (final p in parts) {
        if (run != _run) return;
        await _speaker.say(p);
      }
    } catch (_) {
      // No speech engine on this phone: nothing is read.
    } finally {
      if (run == _run && speaking) {
        speaking = false;
        notifyListeners();
      }
    }
  }

  Future<void> stop() async {
    _run++;
    if (speaking) {
      speaking = false;
      notifyListeners();
    }
    await _speaker.stop();
  }
}

/// The speaker button: reads [answer] (the chat's last answer), or stops.
class ReadAloudButton extends StatelessWidget {
  const ReadAloudButton({super.key, required this.read, required this.answer});
  final ReadAloud read;
  final String answer;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: read,
    builder: (context, _) => IconButton.filledTonal(
      key: const Key('chat-read-aloud'),
      tooltip: read.speaking ? 'Stop reading' : 'Read the last answer aloud',
      iconSize: 16,
      visualDensity: VisualDensity.compact,
      constraints: const BoxConstraints.tightFor(width: 32, height: 32),
      padding: EdgeInsets.zero,
      isSelected: read.speaking,
      onPressed: read.speaking || answer.trim().isNotEmpty ? () => read.toggle(answer) : null,
      icon: Icon(read.speaking ? Icons.stop : Icons.volume_up_outlined),
    ),
  );
}
