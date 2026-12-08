// The run screen's questions (PLAN-MOBILE step 13): a bubble over the run screen while a run of this project waits for
// the owner. It pulses once when a question comes, can be moved to either side, and opens to a sheet over most of the
// screen where the question is answered the Inbox's way; collapsed, the run is seen again and typed words stay. Once a
// question is settled the sheet says so, closes, and the bubble slides away when nothing else waits.

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'inbox.dart';
import 'inbox_screen.dart';

/// What a question is followed by (its key stays when the computer changes it).
String questionKey(InboxItem i) => i.key ?? i.id;

/// The open questions of a project's runs on one computer (blockers and plan changes), oldest first.
List<InboxItem> runQuestions(Inbox inbox, String machineId, String projectId) =>
    inbox.items
        .where(
          (i) =>
              i.machineId == machineId &&
              i.projectId == projectId &&
              i.type == 'answer' &&
              i.status == 'open' &&
              i.form?.runCard == true,
        )
        .toList()
      ..sort((a, b) => a.at.compareTo(b.at));

/// Asks the bubble to open at a question (a waiting line tapped, a push tapped). Kept until a bubble showing that
/// question takes it, so it works when the run screen comes later.
class QuestionOpener extends ChangeNotifier {
  String? _wanted;

  void open(InboxItem i) {
    _wanted = questionKey(i);
    notifyListeners();
  }

  /// The question wanted open, taken once (null: none, or not among `keys`).
  String? take(Iterable<String> keys) {
    final w = _wanted;
    if (w == null || !keys.contains(w)) return null;
    _wanted = null;
    return w;
  }
}

class QuestionBubble extends StatefulWidget {
  const QuestionBubble({
    super.key,
    required this.inbox,
    required this.machineId,
    required this.projectId,
    this.opener,
    this.settledFor = const Duration(milliseconds: 1600),
  });
  final Inbox inbox;
  final String machineId;
  final String projectId;
  final QuestionOpener? opener;

  /// How long the settled line stays before the sheet closes.
  final Duration settledFor;

  @override
  State<QuestionBubble> createState() => _QuestionBubbleState();
}

class _QuestionBubbleState extends State<QuestionBubble>
    with SingleTickerProviderStateMixin {
  late final AnimationController _pulse = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 900),
  );
  late final Animation<double> _scale = TweenSequence<double>([
    TweenSequenceItem(
      tween: Tween<double>(
        begin: 1,
        end: 1.25,
      ).chain(CurveTween(curve: Curves.easeOut)),
      weight: 1,
    ),
    TweenSequenceItem(
      tween: Tween<double>(
        begin: 1.25,
        end: 1,
      ).chain(CurveTween(curve: Curves.elasticOut)),
      weight: 2,
    ),
  ]).animate(_pulse);

  final _seen = <String>{};
  final _words = <String, TextEditingController>{};
  bool _open = false;
  bool _left = false;
  String? _at;
  String? _settled;
  Timer? _closing;

  List<InboxItem> get _items =>
      runQuestions(widget.inbox, widget.machineId, widget.projectId);

  @override
  void initState() {
    super.initState();
    widget.inbox.addListener(_changed);
    widget.opener?.addListener(_changed);
    _changed();
  }

  @override
  void didUpdateWidget(QuestionBubble old) {
    super.didUpdateWidget(old);
    if (old.inbox != widget.inbox) {
      old.inbox.removeListener(_changed);
      widget.inbox.addListener(_changed);
    }
    if (old.opener != widget.opener) {
      old.opener?.removeListener(_changed);
      widget.opener?.addListener(_changed);
    }
  }

  @override
  void dispose() {
    widget.inbox.removeListener(_changed);
    widget.opener?.removeListener(_changed);
    _closing?.cancel();
    _pulse.dispose();
    for (final c in _words.values) {
      c.dispose();
    }
    super.dispose();
  }

  /// A new question pulses the bubble once; one asked open opens the sheet at it; words of questions gone go too.
  void _changed() {
    if (!mounted) return;
    final keys = [for (final i in _items) questionKey(i)];
    if (keys.any((k) => !_seen.contains(k))) {
      _seen.addAll(keys);
      _pulse.forward(from: 0);
    }
    final wanted = widget.opener?.take(keys);
    for (final k in _words.keys.where((k) => !keys.contains(k)).toList()) {
      // Thrown away after the frame, once the question's form that used it is gone.
      final gone = _words.remove(k)!;
      WidgetsBinding.instance.addPostFrameCallback((_) => gone.dispose());
    }
    setState(() {
      if (wanted != null) {
        _at = wanted;
        _open = true;
        _settled = null;
      }
    });
  }

  void _done(String text) {
    _closing?.cancel();
    setState(() => _settled = text.isEmpty ? 'Done.' : text);
    _closing = Timer(widget.settledFor, () {
      if (!mounted) return;
      setState(() {
        _settled = null;
        _open = false;
        _at = null;
      });
    });
  }

  @override
  Widget build(BuildContext context) {
    final items = _items;
    final n = items.indexWhere((i) => questionKey(i) == _at);
    final shown = n >= 0 ? n : 0;
    final open = _open && (items.isNotEmpty || _settled != null);
    return LayoutBuilder(
      builder: (context, box) => Stack(
        children: [
          if (open)
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              height: box.maxHeight * 0.7,
              child: _sheet(items, shown),
            ),
          Positioned(
            bottom: Space.s4,
            left: _left ? Space.edge : null,
            right: _left ? null : Space.edge,
            child: _bubble(items.length, visible: items.isNotEmpty && !open),
          ),
        ],
      ),
    );
  }

  Widget _bubble(int count, {required bool visible}) {
    final c = Theme.of(context).colorScheme;
    return IgnorePointer(
      ignoring: !visible,
      child: AnimatedSlide(
        offset: visible ? Offset.zero : Offset(_left ? -2 : 2, 0),
        duration: const Duration(milliseconds: 300),
        curve: Curves.easeInOut,
        child: AnimatedOpacity(
          opacity: visible ? 1 : 0,
          duration: const Duration(milliseconds: 300),
          child: ScaleTransition(
            scale: _scale,
            child: GestureDetector(
              // Moved aside: it goes to the other side of the screen.
              onHorizontalDragEnd: (d) {
                final v = d.primaryVelocity ?? 0;
                if (v != 0) setState(() => _left = v < 0);
              },
              child: Semantics(
                button: true,
                label: count == 1
                    ? 'A question is waiting'
                    : '$count questions are waiting',
                // The count sits on the circle's edge; the icon stays in its middle.
                child: Badge(
                  isLabelVisible: count > 1,
                  label: Text(
                    '$count',
                    key: const Key('question-bubble-count'),
                  ),
                  child: Material(
                    key: const Key('question-bubble'),
                    color: c.primary,
                    shape: const CircleBorder(),
                    elevation: 6,
                    child: InkWell(
                      customBorder: const CircleBorder(),
                      onTap: () => setState(() {
                        _open = true;
                        _settled = null;
                      }),
                      child: SizedBox(
                        width: 56,
                        height: 56,
                        child: Center(
                          child: Icon(
                            Icons.question_answer_outlined,
                            key: const Key('question-bubble-icon'),
                            color: c.onPrimary,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _sheet(List<InboxItem> items, int shown) {
    final t = Theme.of(context).textTheme;
    final settled = _settled;
    void go(int to) => setState(() => _at = questionKey(items[to]));
    final item = items.isEmpty ? null : items[shown];
    return Material(
      key: const Key('question-sheet'),
      elevation: 12,
      borderRadius: const BorderRadius.vertical(top: Radius.circular(16)),
      clipBehavior: Clip.antiAlias,
      child: Column(
        children: [
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            // Pulled down: collapsed back to the bubble; sideways: the next or the earlier question.
            onVerticalDragEnd: (d) {
              if ((d.primaryVelocity ?? 0) > 0) setState(() => _open = false);
            },
            onHorizontalDragEnd: (d) {
              final v = d.primaryVelocity ?? 0;
              if (v < 0 && shown < items.length - 1) go(shown + 1);
              if (v > 0 && shown > 0) go(shown - 1);
            },
            child: Padding(
              padding: const EdgeInsets.fromLTRB(
                Space.edge,
                Space.s2,
                Space.s2,
                0,
              ),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      settled != null || items.length < 2
                          ? 'Waiting for you'
                          : 'Question ${shown + 1} of ${items.length}',
                      key: const Key('question-sheet-head'),
                      style: t.titleSmall,
                    ),
                  ),
                  if (settled == null && items.length > 1) ...[
                    IconButton(
                      key: const Key('question-earlier'),
                      tooltip: 'Earlier question',
                      icon: const Icon(Icons.chevron_left),
                      onPressed: shown > 0 ? () => go(shown - 1) : null,
                    ),
                    IconButton(
                      key: const Key('question-next'),
                      tooltip: 'Next question',
                      icon: const Icon(Icons.chevron_right),
                      onPressed: shown < items.length - 1
                          ? () => go(shown + 1)
                          : null,
                    ),
                  ],
                  IconButton(
                    key: const Key('question-collapse'),
                    tooltip: 'Back to the run',
                    icon: const Icon(Icons.expand_more),
                    onPressed: () => setState(() => _open = false),
                  ),
                ],
              ),
            ),
          ),
          const Divider(height: 1),
          Expanded(
            child: settled != null || item == null
                ? Center(
                    child: Padding(
                      padding: const EdgeInsets.all(Space.edge),
                      child: Text(
                        settled ?? '',
                        key: const Key('question-settled'),
                        textAlign: TextAlign.center,
                      ),
                    ),
                  )
                : InboxItemBody(
                    key: ValueKey('question-${questionKey(item)}'),
                    inbox: widget.inbox,
                    item: item,
                    words: _words.putIfAbsent(
                      questionKey(item),
                      TextEditingController.new,
                    ),
                    onSettled: _done,
                  ),
          ),
        ],
      ),
    );
  }
}
