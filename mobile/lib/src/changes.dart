// A run's changes on the phone (PLAN-MOBILE step 9): the files changed since the run started, read from the master's
// own snapshot (git or not), each opened alone as a unified diff with line numbers, the next and the one before a
// tap away. A step's changes are the run's diff of only the files that step changed.

import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'links.dart';

/// A changed file as the master's `snapshots_changes` gives it.
class FileChange {
  const FileChange(this.path, this.kind, this.diff);
  final String path;

  /// added, changed or deleted.
  final String kind;
  final String diff;

  /// Lines added and removed, counted from the diff.
  (int, int) get counts {
    var plus = 0, minus = 0;
    for (final l in parseDiff(diff)) {
      if (l.kind == DiffKind.add) plus++;
      if (l.kind == DiffKind.del) minus++;
    }
    return (plus, minus);
  }
}

List<FileChange> parseChanges(Object? json) {
  final v = json is Map<String, dynamic> ? json : const <String, dynamic>{};
  return [
    for (final c in (v['changes'] as List? ?? const []))
      if (c is Map<String, dynamic>)
        FileChange(c['path'] as String? ?? '', c['kind'] as String? ?? 'changed', c['diff'] as String? ?? ''),
  ];
}

enum DiffKind { head, hunk, add, del, same, note }

/// A line of a unified diff, with its numbers in the old and the new text.
class DiffLine {
  const DiffLine(this.kind, this.text, {this.oldNo, this.newNo});
  final DiffKind kind;
  final String text;
  final int? oldNo;
  final int? newNo;
}

final _hunkRe = RegExp(r'^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@(.*)$');

/// Reads a unified diff (git's or Jagnar's own); anything else (a "binary or too large" note) is one note line.
List<DiffLine> parseDiff(String diff) {
  final out = <DiffLine>[];
  var oldNo = 0, newNo = 0;
  var inHunk = false;
  final lines = diff.split('\n');
  if (lines.isNotEmpty && lines.last.isEmpty) lines.removeLast();
  for (final l in lines) {
    final h = _hunkRe.firstMatch(l);
    if (h != null) {
      oldNo = int.parse(h[1]!);
      newNo = int.parse(h[2]!);
      inHunk = true;
      out.add(DiffLine(DiffKind.hunk, l));
      continue;
    }
    if (!inHunk) {
      final head =
          l.startsWith('diff ') ||
          l.startsWith('index ') ||
          l.startsWith('--- ') ||
          l.startsWith('+++ ') ||
          l.startsWith('new file') ||
          l.startsWith('deleted file') ||
          l.startsWith('similarity') ||
          l.startsWith('rename ') ||
          l.startsWith('old mode') ||
          l.startsWith('new mode');
      out.add(DiffLine(head ? DiffKind.head : DiffKind.note, l));
      continue;
    }
    if (l.startsWith('+')) {
      out.add(DiffLine(DiffKind.add, l.substring(1), newNo: newNo++));
    } else if (l.startsWith('-')) {
      out.add(DiffLine(DiffKind.del, l.substring(1), oldNo: oldNo++));
    } else if (l.startsWith('\\')) {
      out.add(DiffLine(DiffKind.note, l));
    } else if (l.startsWith('diff ')) {
      // The next file of a diff with several.
      inHunk = false;
      out.add(DiffLine(DiffKind.head, l));
    } else {
      out.add(DiffLine(DiffKind.same, l.isEmpty ? '' : l.substring(1), oldNo: oldNo++, newNo: newNo++));
    }
  }
  return out;
}

IconData _kindIcon(String kind) => switch (kind) {
  'added' => Icons.add_circle_outline,
  'deleted' => Icons.remove_circle_outline,
  _ => Icons.edit_outlined,
};

/// The files changed since the run's start; `only`: just these (a step's own files).
class ChangesScreen extends StatefulWidget {
  const ChangesScreen({
    super.key,
    required this.links,
    required this.machineId,
    required this.projectId,
    required this.before,
    this.also = const [],
    this.only,
    required this.title,
  });
  final Links links;
  final String machineId;
  final String projectId;

  /// The snapshot the run started from.
  final String before;
  final List<String> also;
  final List<String>? only;
  final String title;

  @override
  State<ChangesScreen> createState() => _ChangesScreenState();
}

class _ChangesScreenState extends State<ChangesScreen> {
  List<FileChange>? _changes;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() => _error = null);
    try {
      final v = await widget.links.call(widget.machineId, 'snapshots_changes', {
        'projectId': widget.projectId,
        'before': widget.before,
        'also': widget.also,
        'git': false,
      });
      final only = widget.only?.toSet();
      final all = parseChanges(v);
      if (!mounted) return;
      setState(
        () => _changes = only == null
            ? all
            : [
                for (final c in all)
                  if (only.contains(c.path)) c,
              ],
      );
    } catch (e) {
      if (mounted) setState(() => _error = '$e');
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final changes = _changes;
    final Widget body;
    if (_error != null) {
      body = ListView(
        children: [
          ListTile(
            key: const Key('changes-error'),
            title: const Text('The changes could not be read'),
            subtitle: Text(_error!),
          ),
        ],
      );
    } else if (changes == null) {
      body = const Center(child: CircularProgressIndicator());
    } else if (changes.isEmpty) {
      body = ListView(
        children: const [
          ListTile(
            key: Key('changes-none'),
            title: Text('No changes'),
            subtitle: Text('No file differs from the start.'),
          ),
        ],
      );
    } else {
      body = ListView.separated(
        key: const Key('changes-list'),
        itemCount: changes.length,
        separatorBuilder: (_, _) => const Divider(height: 1),
        itemBuilder: (context, i) {
          final c = changes[i];
          final (plus, minus) = c.counts;
          final slash = c.path.lastIndexOf('/');
          return ListTile(
            key: Key('change-${c.path}'),
            leading: Icon(_kindIcon(c.kind)),
            title: Text(slash < 0 ? c.path : c.path.substring(slash + 1)),
            subtitle: Text(
              [if (slash >= 0) c.path.substring(0, slash), c.kind].join(' · '),
              style: t.bodySmall,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            trailing: Text.rich(
              TextSpan(
                children: [
                  TextSpan(
                    text: '+$plus ',
                    style: const TextStyle(color: StatusColors.done),
                  ),
                  TextSpan(
                    text: '−$minus',
                    style: const TextStyle(color: StatusColors.failed),
                  ),
                ],
              ),
              style: t.labelMedium,
            ),
            onTap: () => Navigator.of(context).push(
              MaterialPageRoute<void>(
                builder: (_) => DiffScreen(changes: changes, index: i),
              ),
            ),
          );
        },
      );
    }
    return Scaffold(
      appBar: AppBar(title: Text(widget.title)),
      body: RefreshIndicator(onRefresh: _load, child: body),
    );
  }
}

/// One changed file's diff, with the next and the one before a tap away.
class DiffScreen extends StatefulWidget {
  const DiffScreen({super.key, required this.changes, required this.index});
  final List<FileChange> changes;
  final int index;

  @override
  State<DiffScreen> createState() => _DiffScreenState();
}

class _DiffScreenState extends State<DiffScreen> {
  late int _i = widget.index;
  bool _wrap = true;

  @override
  Widget build(BuildContext context) {
    final c = widget.changes[_i];
    final n = widget.changes.length;
    final lines = parseDiff(c.diff);
    final scheme = Theme.of(context).colorScheme;
    final slash = c.path.lastIndexOf('/');
    return Scaffold(
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(slash < 0 ? c.path : c.path.substring(slash + 1), key: const Key('diff-file')),
            Text(
              '${_i + 1} of $n · ${c.kind}',
              key: const Key('diff-place'),
              style: Theme.of(context).textTheme.bodySmall,
            ),
          ],
        ),
        actions: [
          IconButton(
            key: const Key('diff-wrap'),
            tooltip: _wrap ? 'Do not wrap lines' : 'Wrap lines',
            icon: Icon(_wrap ? Icons.wrap_text : Icons.notes),
            onPressed: () => setState(() => _wrap = !_wrap),
          ),
          IconButton(
            key: const Key('diff-before'),
            tooltip: 'The file before',
            icon: const Icon(Icons.chevron_left),
            onPressed: _i > 0 ? () => setState(() => _i--) : null,
          ),
          IconButton(
            key: const Key('diff-next'),
            tooltip: 'The next file',
            icon: const Icon(Icons.chevron_right),
            onPressed: _i < n - 1 ? () => setState(() => _i++) : null,
          ),
        ],
      ),
      body: _lines(context, lines, scheme),
    );
  }

  Widget _lines(BuildContext context, List<DiffLine> lines, ColorScheme scheme) {
    const mono = TextStyle(fontFamily: 'monospace', fontSize: 12.5, height: 1.35);
    final muted = scheme.onSurface.withValues(alpha: 0.5);
    Widget row(DiffLine l) {
      final (Color? bg, String sign, TextStyle style) = switch (l.kind) {
        DiffKind.add => (StatusColors.done.withValues(alpha: 0.16), '+', mono),
        DiffKind.del => (StatusColors.failed.withValues(alpha: 0.16), '−', mono),
        DiffKind.hunk => (scheme.surfaceContainerHighest, '', mono.copyWith(color: StatusColors.running)),
        DiffKind.head => (null, '', mono.copyWith(color: muted)),
        DiffKind.note => (null, '', mono.copyWith(color: muted, fontStyle: FontStyle.italic)),
        DiffKind.same => (null, ' ', mono),
      };
      final numbered = l.kind == DiffKind.add || l.kind == DiffKind.del || l.kind == DiffKind.same;
      return Container(
        color: bg,
        padding: const EdgeInsets.symmetric(horizontal: Space.s2),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: _wrap ? MainAxisSize.max : MainAxisSize.min,
          children: [
            if (numbered) ...[
              SizedBox(
                width: 34,
                child: Text(
                  l.oldNo?.toString() ?? '',
                  textAlign: TextAlign.right,
                  style: mono.copyWith(color: muted),
                ),
              ),
              SizedBox(
                width: 38,
                child: Text(
                  l.newNo?.toString() ?? '',
                  textAlign: TextAlign.right,
                  style: mono.copyWith(color: muted),
                ),
              ),
              SizedBox(
                width: 18,
                child: Text(sign, textAlign: TextAlign.center, style: mono),
              ),
            ],
            if (_wrap) Expanded(child: Text(l.text, style: style)) else Text(l.text, style: style, softWrap: false),
          ],
        ),
      );
    }

    if (lines.isEmpty) {
      return const Center(child: Text('No lines to show.', key: Key('diff-empty')));
    }
    final list = ListView.builder(
      key: const Key('diff-lines'),
      itemCount: lines.length,
      itemBuilder: (_, i) => row(lines[i]),
    );
    if (_wrap) return SelectionArea(child: list);
    // Unwrapped: the whole diff scrolls sideways together.
    return SelectionArea(
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: SizedBox(width: _widest(context, lines, mono), child: list),
      ),
    );
  }

  /// A width that holds the longest line unwrapped (the numbers, the sign and the line, as the font draws them), and
  /// at least the screen.
  double _widest(BuildContext context, List<DiffLine> lines, TextStyle mono) {
    var longest = '';
    for (final l in lines) {
      if (l.text.length > longest.length) longest = l.text;
    }
    final p = TextPainter(
      text: TextSpan(text: longest, style: mono),
      textDirection: TextDirection.ltr,
      textScaler: MediaQuery.textScalerOf(context),
      maxLines: 1,
    )..layout();
    final w = p.width;
    p.dispose();
    final screen = MediaQuery.sizeOf(context).width;
    return [34 + 38 + 18 + Space.s4 + w + 8, screen].reduce((a, b) => a > b ? a : b);
  }
}
