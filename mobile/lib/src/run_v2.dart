// Runner v2's run screen on the phone (PLAN-RUNNER-V2 step 29, "Phone reads the same"): what the window's run screen
// shows (src/lib/components/RunScreen.svelte), read through the master with the same `plan_run_v2_screen` and
// `plan_run_v2_timeline`: what the runner is doing now, what it is waiting for (with the blocker and plan change
// cards, opened from the Inbox), the spend of each step as information only, and the timeline grouped by run. Shown
// only for a plan the master keeps as a v2 plan; for any other plan file it shows nothing. While a run is at work it
// reads again every few seconds, and only the timeline lines after the newest one shown.

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'inbox.dart';
import 'inbox_screen.dart';
import 'links.dart';

double _n(Object? v) => v is num ? v.toDouble() : 0;
int? _i(Object? v) => v is num ? v.toInt() : null;
String _s(Object? v) => v is String ? v : '';
List<Map<String, dynamic>> _maps(Object? v) => [
  for (final x in (v as List? ?? const []))
    if (x is Map<String, dynamic>) x,
];

/// The run the screen is about (the plan's newest v2 run).
class V2Run {
  const V2Run({required this.id, required this.status, required this.startedAt, this.endedAt});
  final String id;

  /// running / finished / stopped / … as the run wrote it.
  final String status;

  /// Seconds since 1970.
  final int startedAt;
  final int? endedAt;

  static V2Run? fromJson(Object? j) {
    if (j is! Map<String, dynamic>) return null;
    return V2Run(
      id: _s(j['id']),
      status: _s(j['status']),
      startedAt: _i(j['startedAt']) ?? 0,
      endedAt: _i(j['endedAt']),
    );
  }
}

/// A step the run is working now.
class V2Doing {
  const V2Doing({
    required this.step,
    required this.title,
    this.model = '',
    this.since,
    this.now = '',
    this.actor = '',
    this.at,
    this.lane,
  });
  final String step;
  final String title;
  final String model;
  final int? since;

  /// The step's newest timeline line in this run.
  final String now;
  final String actor;
  final int? at;

  /// The lane the step works in (from 1) when the run has several agents at a time.
  final int? lane;

  static V2Doing fromJson(Map<String, dynamic> j) => V2Doing(
    step: _s(j['step']),
    title: _s(j['title']),
    model: _s(j['model']),
    since: _i(j['since']),
    now: _s(j['now']),
    actor: _s(j['actor']),
    at: _i(j['at']),
    lane: _i(j['lane']),
  );
}

/// One thing the run waits for.
class V2Waiting {
  const V2Waiting({required this.kind, this.step = '', this.text = '', this.yours = '', this.inbox});

  /// start_form / blocker / change / limit / outage / set_aside
  final String kind;
  final String step;
  final String text;

  /// The owner's part ("" when the run waits it out by itself).
  final String yours;

  /// The key of the Inbox item that carries it (a blocker or a plan change card).
  final String? inbox;

  static V2Waiting fromJson(Map<String, dynamic> j) => V2Waiting(
    kind: _s(j['kind']),
    step: _s(j['step']),
    text: _s(j['text']),
    yours: _s(j['yours']),
    inbox: j['inbox'] is String && (j['inbox'] as String).isNotEmpty ? j['inbox'] as String : null,
  );
}

/// What a step has spent: information only.
class V2Spend {
  const V2Spend({
    required this.step,
    required this.title,
    this.status = '',
    this.runUsd = 0,
    this.usd = 0,
    this.atWork = false,
  });
  final String step;
  final String title;
  final String status;
  final double runUsd;
  final double usd;
  final bool atWork;

  static V2Spend fromJson(Map<String, dynamic> j) => V2Spend(
    step: _s(j['step']),
    title: _s(j['title']),
    status: _s(j['status']),
    runUsd: _n(j['runUsd']),
    usd: _n(j['usd']),
    atWork: j['atWork'] == true,
  );
}

/// The run screen of a v2 plan, as `plan_run_v2_screen` gives it.
class V2Screen {
  const V2Screen({
    this.planId = 0,
    this.title = '',
    this.planStatus = '',
    this.run,
    this.doing = const [],
    this.waiting = const [],
    this.spend = const [],
    this.runUsd = 0,
    this.usd = 0,
    this.lastEvent = 0,
  });
  final int planId;
  final String title;
  final String planStatus;
  final V2Run? run;
  final List<V2Doing> doing;
  final List<V2Waiting> waiting;
  final List<V2Spend> spend;
  final double runUsd;
  final double usd;

  /// The newest timeline id, so only what came after it is read.
  final int lastEvent;

  static V2Screen fromJson(Map<String, dynamic> j) => V2Screen(
    planId: _i(j['planId']) ?? 0,
    title: _s(j['title']),
    planStatus: _s(j['planStatus']),
    run: V2Run.fromJson(j['run']),
    doing: [for (final d in _maps(j['doing'])) V2Doing.fromJson(d)],
    waiting: [for (final w in _maps(j['waiting'])) V2Waiting.fromJson(w)],
    spend: [for (final p in _maps(j['spend'])) V2Spend.fromJson(p)],
    runUsd: _n(j['runUsd']),
    usd: _n(j['usd']),
    lastEvent: _i(j['lastEvent']) ?? 0,
  );

  /// The master's answer to `plan_run_v2_screen`: null when the plan is not a v2 plan.
  static V2Screen? fromAnswer(Object? answer) {
    if (answer is! Map<String, dynamic> || answer['plan'] != true) return null;
    final s = answer['screen'];
    return s is Map<String, dynamic> ? fromJson(s) : null;
  }
}

/// A timeline line.
class V2Line {
  const V2Line({
    required this.id,
    required this.at,
    this.runId,
    this.actor = '',
    this.event = '',
    this.step = '',
    this.text = '',
  });
  final int id;

  /// Seconds since 1970.
  final int at;
  final String? runId;
  final String actor;
  final String event;
  final String step;
  final String text;

  static V2Line fromJson(Map<String, dynamic> j) => V2Line(
    id: _i(j['id']) ?? 0,
    at: _i(j['at']) ?? 0,
    runId: j['runId'] is String ? j['runId'] as String : null,
    actor: _s(j['actor']),
    event: _s(j['event']),
    step: _s(j['step']),
    text: _s(j['text']),
  );

  /// The lines of a `plan_run_v2_timeline` answer.
  static List<V2Line> page(Object? answer) =>
      answer is Map<String, dynamic> ? [for (final l in _maps(answer['lines'])) fromJson(l)] : const [];
}

/// Whether the screen should keep reading: a run is at work.
bool v2Live(V2Screen? s) => s?.run?.status == 'running';

/// A time of day from seconds since 1970, as the timeline shows it ("14:02").
String clockText(int at, {bool utc = false}) {
  final d = DateTime.fromMillisecondsSinceEpoch(at * 1000, isUtc: utc);
  String two(int n) => n.toString().padLeft(2, '0');
  return '${two(d.hour)}:${two(d.minute)}';
}

/// How long since `at` (seconds), in plain words.
String sinceText(int at, int now) {
  final s = now - at < 0 ? 0 : now - at;
  if (s < 60) return 'just now';
  final m = s ~/ 60;
  if (m < 60) return '$m min';
  return '${m ~/ 60} h ${m % 60} min';
}

/// The screen's first line: whether the plan's run is at work, and since when.
String v2Headline(V2Screen s, int now) {
  final run = s.run;
  if (run == null) return 'Not run yet.';
  if (run.status == 'running') return 'Running for ${sinceText(run.startedAt, now)}.';
  return 'The last run ended: ${run.status.replaceAll('_', ' ')}.';
}

/// One "doing now" line.
String doingLine(V2Doing d) {
  final model = d.model.isNotEmpty ? ' · ${d.model}' : '';
  final lane = d.lane != null ? 'Lane ${d.lane} · ' : '';
  return '${lane}Step ${d.step} · ${d.title}$model: ${d.now}';
}

const _waitingTitles = {
  'start_form': 'Start form',
  'blocker': 'Needs you',
  'change': 'Plan change',
  'limit': 'Usage limit',
  'outage': 'Model provider down',
  'set_aside': 'Set aside',
};

/// The short title of a waiting line.
String waitingTitle(V2Waiting w) {
  final title = _waitingTitles[w.kind] ?? w.kind.replaceAll('_', ' ');
  return w.step.isNotEmpty ? '$title · step ${w.step}' : title;
}

/// What the owner can do about a waiting line, or the plain note that the run goes on by itself.
String waitingYours(V2Waiting w) {
  if (w.yours.isNotEmpty) return w.yours;
  if (w.kind == 'limit' || w.kind == 'outage') return 'Nothing to do: the run goes on by itself.';
  return '';
}

/// A cost as the window writes it ("\$0", "\$0.0042", "\$1.25").
String v2Cost(double usd) {
  if (usd == 0) return '\$0';
  if (usd < 0.01) return '\$${usd.toStringAsFixed(4)}';
  return '\$${usd.toStringAsFixed(2)}';
}

/// One step's spend, as information.
String spendLine(V2Spend p) {
  final now = p.atWork ? ' (at work)' : '';
  final before = p.usd > p.runUsd ? ' · ${v2Cost(p.usd)} in all runs' : '';
  return 'Step ${p.step} · ${p.title}$now: ${v2Cost(p.runUsd)} this run$before';
}

/// The whole plan's spend, as information.
String spendTotal(V2Screen s) {
  final before = s.usd > s.runUsd ? ' · ${v2Cost(s.usd)} in all runs' : '';
  return 'Spent ${v2Cost(s.runUsd)} this run$before';
}

/// New lines added to the ones shown: kept in id order, none twice.
List<V2Line> mergeLines(List<V2Line> shown, List<V2Line> more) {
  final byId = <int, V2Line>{for (final l in shown) l.id: l, for (final l in more) l.id: l};
  return byId.values.toList()..sort((a, b) => a.id.compareTo(b.id));
}

/// The newest id shown (0 when none), to read only what came after it.
int newestId(List<V2Line> lines) => lines.fold(0, (n, l) => l.id > n ? l.id : n);

/// The lines of one run (or of the plan, outside any run).
class V2Group {
  V2Group(this.runId, this.title, this.lines);

  /// The run id, or "" for lines outside a run (the plan's interview, start form, changes).
  final String runId;
  final String title;
  final List<V2Line> lines;
}

/// The lines in groups, one per run in the order they came (lines outside a run make their own group).
List<V2Group> lineGroups(List<V2Line> lines, String? current) {
  final out = <V2Group>[];
  for (final l in lines) {
    final id = l.runId ?? '';
    if (out.isNotEmpty && out.last.runId == id) {
      out.last.lines.add(l);
    } else {
      out.add(V2Group(id, _groupTitle(id, current), [l]));
    }
  }
  return out;
}

String _groupTitle(String runId, String? current) {
  if (runId.isEmpty) return 'Plan';
  return runId == current ? 'This run' : 'Run ${runId.length > 8 ? runId.substring(0, 8) : runId}';
}

/// A timeline line as one row: time, who, step and what happened.
String lineText(V2Line l, {bool utc = false}) {
  final step = l.step.isNotEmpty ? ' · step ${l.step}' : '';
  return '${clockText(l.at, utc: utc)}  ${l.actor}$step  ${l.text}';
}

/// The Inbox item that carries a waiting line (its blocker or plan change card), if the phone has it.
InboxItem? cardOf(Inbox? inbox, String machineId, V2Waiting w) {
  final key = w.inbox;
  if (inbox == null || key == null) return null;
  return inbox.items.where((i) => i.machineId == machineId && i.key == key).firstOrNull;
}

/// The run screen of one plan file: nothing at all unless the master keeps it as a v2 plan with something to show.
class V2RunView extends StatefulWidget {
  const V2RunView({
    super.key,
    required this.links,
    required this.machineId,
    required this.projectId,
    required this.file,
    this.inbox,
    this.onOpen,
    this.running = false,
    this.every = const Duration(seconds: 3),
    this.now,
    this.utc = false,
  });
  final Links links;
  final String machineId;
  final String projectId;
  final String file;

  /// The phone's Inbox, where the blocker and plan change cards are opened.
  final Inbox? inbox;

  /// Opens a waiting line's card (the run screen's question bubble); unset: on its own page.
  final void Function(InboxItem item)? onOpen;

  /// The phone knows a run is at work: keep reading.
  final bool running;

  /// How often it reads again while a run is at work.
  final Duration every;

  /// The clock (tests give their own), and whether times show in UTC (tests).
  final DateTime Function()? now;
  final bool utc;

  @override
  State<V2RunView> createState() => _V2RunViewState();
}

class _V2RunViewState extends State<V2RunView> {
  V2Screen? _screen;
  List<V2Line> _lines = const [];
  Timer? _timer;
  bool _reading = false;
  bool _freshAgain = false;
  bool _wasUp = false;

  int get _nowSecs => (widget.now ?? DateTime.now)().millisecondsSinceEpoch ~/ 1000;
  bool get _polling => widget.running || v2Live(_screen);

  @override
  void initState() {
    super.initState();
    widget.links.addListener(_linkChanged);
    widget.inbox?.addListener(_inboxChanged);
    _wasUp = widget.links.stateOf(widget.machineId).up;
    if (_wasUp) unawaited(_refresh(true));
  }

  @override
  void didUpdateWidget(V2RunView old) {
    super.didUpdateWidget(old);
    if (old.inbox != widget.inbox) {
      old.inbox?.removeListener(_inboxChanged);
      widget.inbox?.addListener(_inboxChanged);
    }
    if (old.file != widget.file || old.projectId != widget.projectId || old.machineId != widget.machineId) {
      _screen = null;
      _lines = const [];
      unawaited(_refresh(true));
    } else if (widget.running && !old.running) {
      unawaited(_refresh(false));
    }
    _schedule();
  }

  @override
  void dispose() {
    _timer?.cancel();
    widget.links.removeListener(_linkChanged);
    widget.inbox?.removeListener(_inboxChanged);
    super.dispose();
  }

  /// The link came back: everything is read again.
  void _linkChanged() {
    final up = widget.links.stateOf(widget.machineId).up;
    if (up && !_wasUp) unawaited(_refresh(true));
    _wasUp = up;
    _schedule();
  }

  void _inboxChanged() {
    if (mounted) setState(() {});
  }

  /// Reads again every few seconds only while a run is at work and the link is up.
  void _schedule() {
    final want = _polling && widget.links.stateOf(widget.machineId).up;
    if (want && _timer == null) {
      _timer = Timer.periodic(widget.every, (_) => unawaited(_refresh(false)));
    } else if (!want) {
      _timer?.cancel();
      _timer = null;
    }
  }

  Future<void> _refresh(bool fresh) async {
    if (_reading) {
      // A fresh read asked while another is out (another file, the link back) runs as soon as that one ends.
      if (fresh) _freshAgain = true;
      return;
    }
    _reading = true;
    final key = '${widget.machineId}\n${widget.projectId}\n${widget.file}';
    String now() => '${widget.machineId}\n${widget.projectId}\n${widget.file}';
    try {
      final args = {'projectId': widget.projectId, 'file': widget.file};
      final screen = V2Screen.fromAnswer(await widget.links.call(widget.machineId, 'plan_run_v2_screen', args));
      if (!mounted || key != now()) return;
      if (screen == null) {
        setState(() {
          _screen = null;
          _lines = const [];
        });
        return;
      }
      final after = fresh ? 0 : newestId(_lines);
      var lines = _lines;
      if (fresh || screen.lastEvent > after) {
        final page = V2Line.page(
          await widget.links.call(widget.machineId, 'plan_run_v2_timeline', {...args, 'after': after}),
        );
        if (!mounted || key != now()) return;
        lines = fresh ? page : mergeLines(_lines, page);
      }
      setState(() {
        _screen = screen;
        _lines = lines;
      });
    } catch (_) {
      // Not a v2 plan as far as the phone can tell (an older master, a lost link): nothing is shown.
      if (mounted && key == now() && fresh) {
        setState(() {
          _screen = null;
          _lines = const [];
        });
      }
    } finally {
      _reading = false;
      if (mounted) {
        _schedule();
        if (_freshAgain) {
          _freshAgain = false;
          unawaited(_refresh(true));
        }
      }
    }
  }

  void _open(InboxItem item) => widget.onOpen != null
      ? widget.onOpen!(item)
      : Navigator.of(context).push(
          MaterialPageRoute<void>(
            builder: (_) => InboxItemScreen(inbox: widget.inbox!, item: item),
          ),
        );

  @override
  Widget build(BuildContext context) {
    final s = _screen;
    if (s == null || (s.run == null && s.waiting.isEmpty && _lines.isEmpty)) return const SizedBox.shrink();
    final t = Theme.of(context).textTheme;
    final now = _nowSecs;
    final groups = lineGroups(_lines, s.run?.id);
    Widget head(String text) => Padding(
      padding: const EdgeInsets.only(top: Space.s3, bottom: Space.s1),
      child: Text(text, style: t.titleSmall),
    );
    Widget hint(String text, {Key? key}) => Text(text, key: key, style: t.bodySmall);
    return Card(
      key: Key('v2-run-${widget.file}'),
      margin: const EdgeInsets.symmetric(horizontal: Space.edge, vertical: Space.s2),
      child: Padding(
        padding: const EdgeInsets.all(Space.s4),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(s.title.isNotEmpty ? s.title : widget.file.split('/').last, style: t.titleMedium),
            hint(v2Headline(s, now), key: const Key('v2-headline')),
            head('Doing now'),
            if (s.doing.isEmpty)
              hint(v2Live(s) ? 'Between steps.' : 'Nothing: no run is at work.', key: const Key('v2-doing-none'))
            else
              for (final d in s.doing)
                Padding(
                  key: Key('v2-doing-${d.step}'),
                  padding: const EdgeInsets.symmetric(vertical: Space.s1),
                  child: Text.rich(
                    TextSpan(
                      text: doingLine(d),
                      children: [
                        if (d.since != null)
                          TextSpan(text: ' · at work for ${sinceText(d.since!, now)}', style: t.bodySmall),
                      ],
                    ),
                    style: t.bodyMedium,
                  ),
                ),
            head('Waiting for'),
            if (s.waiting.isEmpty)
              hint('Nothing.', key: const Key('v2-waiting-none'))
            else
              for (final (n, w) in s.waiting.indexed) _waiting(context, n, w),
            if (s.spend.isNotEmpty) ...[
              head('Spend'),
              hint(spendTotal(s), key: const Key('v2-spend-total')),
              for (final p in s.spend)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: Space.s1),
                  child: Text(spendLine(p), style: t.bodySmall),
                ),
            ],
            if (_lines.isNotEmpty) ...[
              head('Timeline'),
              for (final (n, g) in groups.indexed)
                ExpansionTile(
                  key: Key('v2-group-${g.runId}-${g.lines.first.id}'),
                  tilePadding: EdgeInsets.zero,
                  childrenPadding: const EdgeInsets.only(bottom: Space.s2),
                  expandedCrossAxisAlignment: CrossAxisAlignment.start,
                  initiallyExpanded: n == groups.length - 1,
                  title: Text(g.title, style: t.labelLarge),
                  children: [
                    for (final l in g.lines)
                      Padding(
                        key: Key('v2-line-${l.id}'),
                        padding: const EdgeInsets.symmetric(vertical: 2),
                        child: Text(
                          lineText(l, utc: widget.utc),
                          style: t.bodySmall?.copyWith(
                            fontFamily: 'monospace',
                            color: l.actor == 'owner'
                                ? Theme.of(context).colorScheme.primary
                                : l.actor == 'agent' || l.actor == 'doctor'
                                ? Theme.of(context).colorScheme.onSurfaceVariant
                                : null,
                          ),
                        ),
                      ),
                  ],
                ),
            ],
          ],
        ),
      ),
    );
  }

  /// A waiting line; a blocker or plan change opens its card from the Inbox when the phone has it.
  Widget _waiting(BuildContext context, int n, V2Waiting w) {
    final t = Theme.of(context).textTheme;
    final yours = waitingYours(w);
    final card = cardOf(widget.inbox, widget.machineId, w);
    return Container(
      key: Key('v2-waiting-$n'),
      decoration: BoxDecoration(
        border: Border(top: BorderSide(color: Theme.of(context).dividerColor)),
      ),
      child: ListTile(
        contentPadding: EdgeInsets.zero,
        dense: true,
        title: Text.rich(
          TextSpan(
            children: [
              TextSpan(
                text: waitingTitle(w),
                style: const TextStyle(fontWeight: FontWeight.w600),
              ),
              TextSpan(text: ': ${w.text}'),
            ],
          ),
          style: t.bodyMedium,
        ),
        subtitle: yours.isEmpty ? null : Text(yours, style: t.bodySmall),
        trailing: card == null ? null : const Icon(Icons.chevron_right, size: 20),
        onTap: card == null ? null : () => _open(card),
      ),
    );
  }
}
