// Agent answers drawn from their Markdown: headings, lists, quotes, fenced code, and inside a line `code`, **bold**,
// *italic* and [links](…) (shown as their text). Anything else stays plain text, so nothing an agent writes is lost.
import 'package:material_ui/material_ui.dart';

import '../theme.dart';

/// One block of a Markdown text.
sealed class MdBlock {
  const MdBlock();
}

class MdPara extends MdBlock {
  const MdPara(this.text);
  final String text;
}

class MdHeading extends MdBlock {
  const MdHeading(this.level, this.text);
  final int level;
  final String text;
}

/// A list item; [mark] is '•' or the item's number with its dot.
class MdItem extends MdBlock {
  const MdItem(this.mark, this.text, this.depth);
  final String mark;
  final String text;
  final int depth;
}

class MdQuote extends MdBlock {
  const MdQuote(this.text);
  final String text;
}

class MdCode extends MdBlock {
  const MdCode(this.text);
  final String text;
}

class MdRule extends MdBlock {
  const MdRule();
}

final _heading = RegExp(r'^(#{1,6})\s+(.*?)\s*#*\s*$');
final _bullet = RegExp(r'^(\s*)[-*+]\s+(.*)$');
final _numbered = RegExp(r'^(\s*)(\d+)[.)]\s+(.*)$');
final _rule = RegExp(r'^\s*([-*_])(\s*\1){2,}\s*$');

/// Splits [text] into blocks. Lines of one paragraph are joined with a space; an item's following indented lines
/// join the item.
List<MdBlock> mdBlocks(String text) {
  final out = <MdBlock>[];
  final para = <String>[];
  void flush() {
    if (para.isNotEmpty) out.add(MdPara(para.join(' ')));
    para.clear();
  }

  final lines = text.replaceAll('\r\n', '\n').split('\n');
  for (var i = 0; i < lines.length; i++) {
    final line = lines[i];
    final trimmed = line.trimLeft();
    if (trimmed.startsWith('```') || trimmed.startsWith('~~~')) {
      flush();
      final fence = trimmed.substring(0, 3);
      final code = <String>[];
      for (i++; i < lines.length && !lines[i].trimLeft().startsWith(fence); i++) {
        code.add(lines[i]);
      }
      out.add(MdCode(code.join('\n')));
      continue;
    }
    if (trimmed.isEmpty) {
      flush();
      continue;
    }
    if (_rule.hasMatch(line) && para.isEmpty) {
      out.add(const MdRule());
      continue;
    }
    final h = _heading.firstMatch(trimmed);
    if (h != null) {
      flush();
      out.add(MdHeading(h.group(1)!.length, h.group(2)!));
      continue;
    }
    final b = _bullet.firstMatch(line);
    final n = b == null ? _numbered.firstMatch(line) : null;
    if (b != null || n != null) {
      flush();
      final indent = (b ?? n)!.group(1)!.length;
      out.add(MdItem(b != null ? '•' : '${n!.group(2)}.', b != null ? b.group(2)! : n!.group(3)!, indent ~/ 2));
      continue;
    }
    if (trimmed.startsWith('>')) {
      flush();
      final q = trimmed.substring(1).trimLeft();
      final last = out.isEmpty ? null : out.last;
      if (last is MdQuote) {
        out[out.length - 1] = MdQuote(q.isEmpty ? '${last.text}\n' : '${last.text} $q'.trimLeft());
      } else {
        out.add(MdQuote(q));
      }
      continue;
    }
    final last = out.isEmpty ? null : out.last;
    if (para.isEmpty && line.startsWith(' ') && last is MdItem) {
      out[out.length - 1] = MdItem(last.mark, '${last.text} $trimmed', last.depth);
      continue;
    }
    para.add(trimmed);
  }
  flush();
  return out;
}

/// What a run of text inside a line is drawn as.
enum MdStyle { plain, code, bold, italic }

/// Where [mark] next stands in [s] from [from], skipping escaped ones (a backslash before it); -1 if nowhere.
int _closing(String s, String mark, int from) {
  var at = s.indexOf(mark, from);
  while (at > 0 && s[at - 1] == '\\') {
    at = s.indexOf(mark, at + 1);
  }
  return at;
}

/// Splits one line's [text] into runs. A mark without its closing partner stays as written.
List<(String, Set<MdStyle>)> mdRuns(String text) {
  final out = <(String, Set<MdStyle>)>[];
  void add(String s, Set<MdStyle> st) {
    if (s.isEmpty) return;
    if (out.isNotEmpty && out.last.$2.length == st.length && out.last.$2.containsAll(st)) {
      out[out.length - 1] = (out.last.$1 + s, st);
    } else {
      out.add((s, st));
    }
  }

  void walk(String s, Set<MdStyle> st) {
    var plain = StringBuffer();
    var i = 0;
    void emit() {
      add(plain.toString(), st);
      plain = StringBuffer();
    }

    while (i < s.length) {
      final ch = s[i];
      if (ch == '\\' && i + 1 < s.length && r'\`*_[]()#'.contains(s[i + 1])) {
        plain.write(s[i + 1]);
        i += 2;
        continue;
      }
      if (ch == '`') {
        var ticks = 1;
        while (i + ticks < s.length && s[i + ticks] == '`') {
          ticks++;
        }
        final mark = '`' * ticks;
        final end = s.indexOf(mark, i + ticks);
        if (end > i + ticks) {
          emit();
          add(s.substring(i + ticks, end).trim(), {...st, MdStyle.code});
          i = end + ticks;
          continue;
        }
      }
      if ((ch == '*' || ch == '_') && i + 1 < s.length && s[i + 1] == ch) {
        final mark = ch * 2;
        final end = _closing(s, mark, i + 2);
        if (end > i + 2) {
          emit();
          walk(s.substring(i + 2, end), {...st, MdStyle.bold});
          i = end + 2;
          continue;
        }
      }
      if ((ch == '*' || ch == '_') && i + 1 < s.length && s[i + 1] != ' ' && s[i + 1] != ch) {
        // A '_' inside a word (snake_case) is not a mark.
        final wordBefore = ch == '_' && i > 0 && RegExp(r'\w').hasMatch(s[i - 1]);
        var end = _closing(s, ch, i + 1);
        while (end > 0 && end + 1 < s.length && s[end + 1] == ch) {
          end = _closing(s, ch, end + 2);
        }
        final wordAfter = ch == '_' && end > 0 && end + 1 < s.length && RegExp(r'\w').hasMatch(s[end + 1]);
        if (!wordBefore && !wordAfter && end > i + 1 && s[end - 1] != ' ') {
          emit();
          walk(s.substring(i + 1, end), {...st, MdStyle.italic});
          i = end + 1;
          continue;
        }
      }
      if (ch == '[') {
        final close = s.indexOf('](', i + 1);
        final end = close < 0 ? -1 : s.indexOf(')', close + 2);
        if (close > i && end > close) {
          emit();
          walk(s.substring(i + 1, close), st);
          i = end + 1;
          continue;
        }
      }
      plain.write(ch);
      i++;
    }
    emit();
  }

  walk(text, const {});
  return out;
}

/// The Markdown [text] as selectable text, in [style] (the body style by default).
class MarkdownText extends StatelessWidget {
  const MarkdownText(this.text, {super.key, this.style});
  final String text;
  final TextStyle? style;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final t = theme.textTheme;
    final c = theme.colorScheme;
    final base = style ?? t.bodyMedium ?? const TextStyle();
    final codeStyle = base.copyWith(
      fontFamily: 'monospace',
      fontSize: (base.fontSize ?? 14) * 0.92,
      backgroundColor: c.surfaceContainerHighest,
    );

    TextSpan line(String s, TextStyle on) => TextSpan(
      style: on,
      children: [
        for (final (run, st) in mdRuns(s))
          TextSpan(
            text: run,
            style: st.contains(MdStyle.code)
                ? codeStyle.copyWith(
                    fontWeight: st.contains(MdStyle.bold) ? FontWeight.w600 : null,
                    fontStyle: st.contains(MdStyle.italic) ? FontStyle.italic : null,
                  )
                : TextStyle(
                    fontWeight: st.contains(MdStyle.bold) ? FontWeight.w600 : null,
                    fontStyle: st.contains(MdStyle.italic) ? FontStyle.italic : null,
                  ),
          ),
      ],
    );

    final blocks = mdBlocks(text);
    final children = <Widget>[];
    for (var i = 0; i < blocks.length; i++) {
      final b = blocks[i];
      final gap = i == 0 ? 0.0 : (b is MdItem && blocks[i - 1] is MdItem ? Space.s1 : Space.s2);
      children.add(SizedBox(height: gap));
      children.add(switch (b) {
        MdPara(:final text) => SelectableText.rich(line(text, base)),
        MdHeading(:final level, :final text) => SelectableText.rich(
          line(text, (level <= 2 ? t.titleMedium : t.titleSmall) ?? base),
        ),
        MdItem(:final mark, :final text, :final depth) => Padding(
          padding: EdgeInsets.only(left: depth * Space.s4),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                width: mark == '•' ? Space.s4 : Space.s6,
                child: Text(mark, style: base),
              ),
              Expanded(child: SelectableText.rich(line(text, base))),
            ],
          ),
        ),
        MdQuote(:final text) => Container(
          padding: const EdgeInsets.only(left: Space.s3),
          decoration: BoxDecoration(
            border: Border(left: BorderSide(color: c.outlineVariant, width: 3)),
          ),
          child: SelectableText.rich(line(text, base.copyWith(color: c.onSurfaceVariant))),
        ),
        MdCode(:final text) => Container(
          width: double.infinity,
          padding: const EdgeInsets.all(Space.s3),
          decoration: BoxDecoration(color: c.surfaceContainerHighest, borderRadius: BorderRadius.circular(Space.s2)),
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: SelectableText(text, style: codeStyle.copyWith(backgroundColor: Colors.transparent)),
          ),
        ),
        MdRule() => const Divider(),
      });
    }
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: children);
  }
}
