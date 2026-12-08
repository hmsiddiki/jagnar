// Runs from the phone (PLAN-MOBILE step 7): the picked project's plans with how far each is, and its run as the
// master shows it, live: the step at work, every step's state, cost and tokens. Start (or Resume a paused run),
// Pause and Stop go to the master; a start takes the project's kept start (the window's last settings), so the phone
// needs no agent settings. The run is watched again whenever the link comes back. A plan the master keeps as a
// Runner v2 plan also shows its run screen (run_v2.dart): doing now, waiting for with its cards, spend and timeline.

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'changes.dart';
import 'inbox.dart';
import 'links.dart';
import 'pictures.dart';
import 'projects.dart' show RoadDot, roadText;
import 'question_bubble.dart';
import 'run_v2.dart';

/// Files in a project that look like plans, the most likely first (the window's `findTaskLists`).
List<String> findPlans(List<String> paths) {
  final re = RegExp(r'(^|/)[^/]*(task[-_ ]?list|todo|plan|roadmap)[^/]*\.md$', caseSensitive: false);
  final notPlans = RegExp(r'(^|/)(node_modules|vendor|backups?|\.history)/', caseSensitive: false);
  final archive = RegExp(r'\.archive\.md$', caseSensitive: false);
  final out = [
    for (final p in paths)
      if (re.hasMatch(p) && !notPlans.hasMatch(p) && !archive.hasMatch(p)) p,
  ];
  out.sort((a, b) {
    final d = a.split('/').length - b.split('/').length;
    return d != 0 ? d : a.compareTo(b);
  });
  return out;
}

/// A plan's step as its file has it.
class PlanStep {
  const PlanStep(this.mark, this.number, this.title);

  /// ' ' not started, '-' in progress, 'x' done, '!' blocked.
  final String mark;
  final String? number;
  final String title;
}

final _stepRe = RegExp(r'^( ?)- \[([ xX!-])\] (.*)$');
final _titleRe = RegExp(r'^\*\*(?:(\d+[a-z]?(?:-\d+)?)\.\s+)?(.+?)\*\*\s*(.*)$');
final _plainRe = RegExp(r'^(\d+[a-z]?(?:-\d+)?)\.\s+(.+)$');

/// The steps of a plan's text (the window's `parsePlan`, only what the phone shows).
List<PlanStep> parseSteps(String text) {
  final out = <PlanStep>[];
  for (final line in text.split(RegExp(r'\r?\n'))) {
    final m = _stepRe.firstMatch(line);
    if (m == null) continue;
    final mark = m[2] == 'X' ? 'x' : m[2]!;
    final rest = m[3]!;
    final t = _titleRe.firstMatch(rest);
    if (t != null) {
      out.add(PlanStep(mark, t[1], t[2]!.trim()));
      continue;
    }
    final p = _plainRe.firstMatch(rest.trim());
    out.add(p != null ? PlanStep(mark, p[1], p[2]!.trim()) : PlanStep(mark, null, rest.trim()));
  }
  return out;
}

/// A plan file of the project, with how far it is.
class PlanFile {
  const PlanFile(this.path, this.steps);
  final String path;
  final List<PlanStep> steps;
  int get done => steps.where((s) => s.mark == 'x').length;
}

/// A step of a run as the master shows it.
class RunStep {
  const RunStep({
    this.number,
    required this.title,
    required this.status,
    this.costUsd = 0,
    this.tokens = 0,
    this.sessions = const [],
    this.changed = const [],
  });
  final String? number;
  final String title;

  /// waiting, running, done, blocked, failed, skipped, held, set-aside.
  final String status;
  final double costUsd;
  final double tokens;

  /// Its tries' agent sessions, oldest first (for their pictures).
  final List<String> sessions;

  /// The files it changed.
  final List<String> changed;

  String get label => number == null ? title : '$number. $title';

  /// Its sessions named for a list: "3. Runs", or "3. Runs, try 2" when it was tried again.
  List<StepSession> get named => [
    for (var i = 0; i < sessions.length; i++)
      StepSession(sessions.length == 1 ? label : '$label, try ${i + 1}', sessions[i]),
  ];
}

/// A project's run as the master shows it (its RunView).
class RunState {
  const RunState({
    this.file,
    this.status,
    this.steps = const [],
    this.running = false,
    this.pausing = false,
    this.stopping = false,
    this.model = '',
    this.error,
    this.waitingAnswers = 0,
    this.costUsd = 0,
    this.inputTokens = 0,
    this.outputTokens = 0,
    this.snapshot,
    this.snapshotAlso = const [],
  });

  /// The run's plan file and status (running, done, stopped, failed, needs-you, paused); null: no run yet.
  final String? file;
  final String? status;
  final List<RunStep> steps;
  final bool running;
  final bool pausing;
  final bool stopping;
  final String model;
  final String? error;
  final int waitingAnswers;
  final double costUsd;
  final double inputTokens;
  final double outputTokens;

  /// The master's snapshot of the project when the run started (its changes are read against it), and the folders
  /// it followed whatever ignore rules say.
  final String? snapshot;
  final List<String> snapshotAlso;

  /// Every step's sessions, oldest first.
  List<StepSession> get sessions => [for (final s in steps) ...s.named];

  RunStep? get current => steps.where((s) => s.status == 'running').firstOrNull;
  int get doneSteps => steps.where((s) => s.status == 'done').length;
  bool get paused => !running && status == 'paused';

  static double _n(Object? v) => v is num ? v.toDouble() : 0;

  static RunState fromJson(Object? json) {
    final v = json is Map<String, dynamic> ? json : const <String, dynamic>{};
    final run = v['run'] is Map<String, dynamic> ? v['run'] as Map<String, dynamic> : null;
    var cost = 0.0, input = 0.0, output = 0.0;
    final steps = <RunStep>[];
    for (final s in (run?['steps'] as List? ?? const [])) {
      if (s is! Map<String, dynamic>) continue;
      var c = 0.0, t = 0.0;
      final sessions = <String>[];
      for (final a in (s['attempts'] as List? ?? const [])) {
        if (a is! Map<String, dynamic>) continue;
        final id = a['sessionId'];
        if (id is String && id.isNotEmpty && !sessions.contains(id)) sessions.add(id);
        c += _n(a['costUsd']);
        input += _n(a['inputTokens']);
        output += _n(a['outputTokens']);
        t += _n(a['inputTokens']) + _n(a['outputTokens']);
      }
      cost += c;
      steps.add(
        RunStep(
          number: s['number'] as String?,
          title: s['title'] as String? ?? '',
          status: s['status'] as String? ?? 'waiting',
          costUsd: c,
          tokens: t,
          sessions: sessions,
          changed: [for (final f in (s['changed'] as List? ?? const [])) '$f'],
        ),
      );
    }
    final snap = run?['snapshot'];
    // The decider's calls and the finishing pass count in the run's cost (the window's runTotals).
    for (final d in (run?['deciderCalls'] as List? ?? const [])) {
      if (d is Map<String, dynamic>) cost += _n(d['costUsd']);
    }
    final finish = run?['finish'];
    if (finish is Map<String, dynamic>) cost += _n(finish['costUsd']);
    return RunState(
      file: run?['file'] as String?,
      status: run?['status'] as String?,
      steps: steps,
      running: v['running'] == true,
      pausing: v['pausing'] == true,
      stopping: v['stopping'] == true,
      model: v['currentModel'] as String? ?? '',
      error: v['error'] as String?,
      waitingAnswers: (v['waitingAnswers'] as num?)?.toInt() ?? 0,
      costUsd: cost,
      inputTokens: input,
      outputTokens: output,
      snapshot: snap is Map<String, dynamic> ? snap['id'] as String? : null,
      snapshotAlso: snap is Map<String, dynamic>
          ? [for (final f in (snap['also'] as List? ?? const [])) '$f']
          : const [],
    );
  }
}

String statusText(RunState r) {
  // The master keeps the flags after the run ends; they mean something only while it goes.
  if (r.running && r.stopping) return 'Stopping…';
  if (r.running && r.pausing) return 'Pausing…';
  if (r.running) return r.waitingAnswers > 0 ? 'Running, waiting for your answer' : 'Running';
  return switch (r.status) {
    'done' => 'Done',
    'stopped' => 'Stopped',
    'failed' => 'Failed',
    'needs-you' => 'Needs you',
    'paused' => 'Paused',
    _ => 'Not running',
  };
}

/// 1234 → "1.2k", 2500000 → "2.5M".
String tokensText(double n) {
  if (n >= 1e6) return '${(n / 1e6).toStringAsFixed(1)}M';
  if (n >= 1e3) return '${(n / 1e3).toStringAsFixed(1)}k';
  return n.round().toString();
}

String costText(double usd) => '\$${usd.toStringAsFixed(2)}';

IconData _stepIcon(String status) => switch (status) {
  'done' => Icons.check_circle,
  'running' => Icons.play_circle,
  'failed' => Icons.error,
  'blocked' => Icons.block,
  'skipped' => Icons.skip_next,
  'held' || 'set-aside' => Icons.pause_circle_outline,
  _ => Icons.radio_button_unchecked,
};

String _planName(String path) => path.split('/').last;

class RunsScreen extends StatefulWidget {
  const RunsScreen({super.key, required this.picked, required this.links, this.inbox, this.opener});
  final Picked picked;
  final Links links;

  /// The phone's Inbox, where a v2 plan's blocker and plan change cards open.
  final Inbox? inbox;

  /// Opens the question bubble at a question (a tapped push); the screen keeps its own when unset.
  final QuestionOpener? opener;

  @override
  State<RunsScreen> createState() => _RunsScreenState();
}

class _RunsScreenState extends State<RunsScreen> {
  List<PlanFile>? _plans;

  /// Every file that looks like a plan (a v2 plan the master keeps may have no - [ ] steps in its file).
  List<String> _planPaths = const [];
  String? _plansError;
  bool _loadingPlans = false;
  RunState? _run;
  String? _watchError;
  StreamSubscription<Watched>? _watching;
  bool _wasUp = false;
  bool _busy = false;

  String get _id => widget.picked.machine.id;
  String get _pid => widget.picked.project.id;

  /// The question bubble's opener: the app's (a tapped push), else this screen's own.
  late final QuestionOpener _ownOpener = QuestionOpener();
  QuestionOpener get _opener => widget.opener ?? _ownOpener;

  @override
  void initState() {
    super.initState();
    widget.links.addListener(_changed);
    _changed();
  }

  @override
  void dispose() {
    widget.links.removeListener(_changed);
    _watching?.cancel();
    _ownOpener.dispose();
    super.dispose();
  }

  /// The link came up (again): the run is watched and the plans read.
  void _changed() {
    final up = widget.links.stateOf(_id).up;
    if (up && !_wasUp) {
      _watch();
      _loadPlans();
    }
    _wasUp = up;
    if (mounted) setState(() {});
  }

  void _watch() {
    _watching?.cancel();
    _watchError = null;
    _watching = widget.links
        .watch(_id, 'plan_run_watch', {'projectId': _pid})
        .listen(
          (w) {
            final Object? view;
            if (w.isAnswer) {
              view = w.value;
            } else {
              final e = w.value;
              if (e is! Map<String, dynamic> || e['kind'] != 'view') return;
              view = e['view'];
            }
            final was = _run;
            final now = RunState.fromJson(view);
            setState(() => _run = now);
            // A run that ended, or a step it finished, changed its plan's marks.
            if (was != null && ((was.running && !now.running) || now.doneSteps != was.doneSteps)) _loadPlans();
          },
          onError: (Object e) {
            if (mounted) setState(() => _watchError = '$e');
          },
        );
  }

  Future<void> _loadPlans() async {
    if (!mounted) return;
    setState(() {
      _loadingPlans = true;
      _plansError = null;
    });
    try {
      final all = await widget.links.call(_id, 'files_markdown', {'projectId': _pid});
      final paths = findPlans([for (final p in (all as List? ?? const [])) '$p']);
      final plans = <PlanFile>[];
      for (final path in paths) {
        final f = await widget.links.call(_id, 'files_read', {'projectId': _pid, 'path': path});
        final text = f is Map<String, dynamic> ? f['text'] as String? ?? '' : '';
        final steps = parseSteps(text);
        if (steps.isNotEmpty) plans.add(PlanFile(path, steps));
      }
      if (!mounted) return;
      setState(() {
        _plans = plans;
        _planPaths = paths;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() => _plansError = '$e');
    } finally {
      if (mounted) setState(() => _loadingPlans = false);
    }
  }

  Future<void> _do(String cmd, Map<String, Object?> args) async {
    setState(() => _busy = true);
    try {
      await widget.links.call(_id, cmd, {'projectId': _pid, ...args});
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _start(String file) => _do('plan_run_start_kept', {'file': file});

  /// The run's changes since it started; `step`: only the files that step changed.
  void _changes(RunState run, RunStep? step) => Navigator.of(context).push(
    MaterialPageRoute<void>(
      builder: (_) => ChangesScreen(
        links: widget.links,
        machineId: _id,
        projectId: _pid,
        before: run.snapshot!,
        also: run.snapshotAlso,
        only: step?.changed,
        title: step == null ? 'Changes of the run' : 'Changes of step ${step.label}',
      ),
    ),
  );

  void _pictures(List<StepSession> sessions, String title) => Navigator.of(context).push(
    MaterialPageRoute<void>(
      builder: (_) => PicturesScreen(links: widget.links, machineId: _id, sessions: sessions, title: title),
    ),
  );

  /// A step's changes and pictures, to pick from.
  void _stepSheet(RunState run, RunStep s) => showModalBottomSheet<void>(
    context: context,
    builder: (sheet) => SafeArea(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          ListTile(title: Text(s.label, style: Theme.of(sheet).textTheme.titleMedium)),
          ListTile(
            key: const Key('step-changes'),
            leading: const Icon(Icons.difference_outlined),
            title: const Text('Changes'),
            subtitle: Text(
              s.changed.isEmpty ? 'No files changed' : '${s.changed.length} file${s.changed.length == 1 ? '' : 's'}',
            ),
            enabled: run.snapshot != null && s.changed.isNotEmpty,
            onTap: () {
              Navigator.of(sheet).pop();
              _changes(run, s);
            },
          ),
          ListTile(
            key: const Key('step-pictures'),
            leading: const Icon(Icons.photo_library_outlined),
            title: const Text('Pictures'),
            enabled: s.sessions.isNotEmpty,
            onTap: () {
              Navigator.of(sheet).pop();
              _pictures(s.named, 'Pictures of step ${s.label}');
            },
          ),
        ],
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final up = widget.links.stateOf(_id).up;
    final run = _run;
    final inbox = widget.inbox;
    return Stack(
      children: [
        _list(context, run, up),
        // The questions of this project's runs, over the run screen.
        if (inbox != null)
          Positioned.fill(
            child: QuestionBubble(
              key: ValueKey('questions-$_id-$_pid'),
              inbox: inbox,
              machineId: _id,
              projectId: _pid,
              opener: _opener,
            ),
          ),
      ],
    );
  }

  Widget _list(BuildContext context, RunState? run, bool up) {
    final t = Theme.of(context).textTheme;
    final p = widget.picked;
    final machine = p.machine.name.isEmpty ? 'Unnamed computer' : p.machine.name;
    final state = widget.links.stateOf(_id);
    return RefreshIndicator(
      onRefresh: up ? _loadPlans : () async {},
      child: ListView(
        key: const Key('runs-screen'),
        children: [
          ListTile(
            key: const Key('runs-picked'),
            title: Text('${p.project.name.isEmpty ? p.project.path : p.project.name} on $machine'),
            subtitle: Row(
              children: [
                RoadDot(state),
                const SizedBox(width: Space.s2),
                Expanded(child: Text(roadText(state), style: t.bodySmall)),
              ],
            ),
          ),
          if (_watchError != null)
            _note(context, 'The run could not be followed', _watchError!)
          else if (run != null && run.file != null)
            _runCard(context, run, up),
          if (run?.error != null) _note(context, 'The last run said', run!.error!, key: const Key('run-error')),
          // Runner v2's run screen of each plan the master keeps as a v2 plan (nothing for any other plan).
          for (final path in _planPaths)
            V2RunView(
              key: ValueKey('v2-$_id-$_pid-$path'),
              links: widget.links,
              machineId: _id,
              projectId: _pid,
              file: path,
              inbox: widget.inbox,
              onOpen: _opener.open,
              running: run?.running == true && run?.file == path,
            ),
          const Divider(height: 1),
          Padding(
            padding: const EdgeInsets.fromLTRB(Space.edge, Space.s4, Space.edge, Space.s1),
            child: Text('Plans', style: t.titleSmall),
          ),
          ..._planList(context, run, up),
        ],
      ),
    );
  }

  Widget _note(BuildContext context, String title, String text, {Key? key}) {
    final t = Theme.of(context).textTheme;
    return Padding(
      key: key,
      padding: const EdgeInsets.symmetric(horizontal: Space.edge, vertical: Space.s2),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(title, style: t.titleSmall),
          Text(text, style: t.bodySmall),
        ],
      ),
    );
  }

  /// The plan's last run ended before its steps did (needs you, stopped, failed or paused) and steps are left: the
  /// card says Resume, as the window's plan view does, and the list has no Start for that plan.
  bool _canResume(RunState? run) {
    if (run == null || run.running || run.file == null || run.status == 'done') return false;
    final plan = _plans?.where((p) => p.path == run.file).firstOrNull;
    return plan == null ? run.paused : plan.steps.any((s) => s.mark != 'x');
  }

  Widget _runCard(BuildContext context, RunState run, bool up) {
    final t = Theme.of(context).textTheme;
    final current = run.current;
    final canAct = up && !_busy;
    // The whole plan's steps, as its file marks them (a run works only the steps still open, so its own count is
    // smaller); the run's count until the file is read.
    final plan = _plans?.where((p) => p.path == run.file).firstOrNull;
    final (done, total) = plan != null ? (plan.done, plan.steps.length) : (run.doneSteps, run.steps.length);
    return Card(
      key: const Key('run-card'),
      margin: const EdgeInsets.symmetric(horizontal: Space.edge, vertical: Space.s2),
      child: Padding(
        padding: const EdgeInsets.all(Space.s4),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Expanded(child: Text(_planName(run.file!), style: t.titleMedium)),
                Text(statusText(run), key: const Key('run-status'), style: t.labelLarge),
              ],
            ),
            const SizedBox(height: Space.s2),
            if (current != null)
              Text('Step ${current.label}', key: const Key('run-current'), style: t.bodyMedium)
            else
              Text('$done of $total steps done', key: const Key('run-done'), style: t.bodyMedium),
            const SizedBox(height: Space.s1),
            Text(
              [
                costText(run.costUsd),
                '${tokensText(run.inputTokens)} in · ${tokensText(run.outputTokens)} out',
                if (run.running && run.model.isNotEmpty) run.model,
              ].join(' · '),
              key: const Key('run-totals'),
              style: t.bodySmall,
            ),
            if (total > 0) ...[
              const SizedBox(height: Space.s2),
              LinearProgressIndicator(
                key: const Key('run-progress'),
                value: done / total,
                // The track plainly lighter than the bar, so an empty bar never reads as a full one.
                backgroundColor: Theme.of(context).colorScheme.surfaceContainerHighest,
                color: Theme.of(context).colorScheme.primary,
              ),
            ],
            const SizedBox(height: Space.s3),
            Wrap(
              spacing: Space.s2,
              children: [
                if (run.running) ...[
                  OutlinedButton.icon(
                    key: const Key('run-pause'),
                    onPressed: canAct && !run.pausing && !run.stopping ? () => _do('plan_run_pause', {}) : null,
                    icon: const Icon(Icons.pause),
                    label: const Text('Pause'),
                  ),
                  OutlinedButton.icon(
                    key: const Key('run-stop'),
                    onPressed: canAct && !run.stopping ? () => _do('plan_run_stop', {}) : null,
                    icon: const Icon(Icons.stop),
                    label: const Text('Stop'),
                  ),
                ] else if (_canResume(run))
                  FilledButton.icon(
                    key: const Key('run-resume'),
                    onPressed: canAct ? () => _start(run.file!) : null,
                    icon: const Icon(Icons.play_arrow),
                    label: const Text('Resume'),
                  ),
                if (run.snapshot != null)
                  OutlinedButton.icon(
                    key: const Key('run-changes'),
                    onPressed: up ? () => _changes(run, null) : null,
                    icon: const Icon(Icons.difference_outlined),
                    label: const Text('Changes'),
                  ),
                if (run.sessions.isNotEmpty)
                  OutlinedButton.icon(
                    key: const Key('run-pictures'),
                    onPressed: up ? () => _pictures(run.sessions, 'Pictures of the run') : null,
                    icon: const Icon(Icons.photo_library_outlined),
                    label: const Text('Pictures'),
                  ),
              ],
            ),
            if (run.steps.isNotEmpty)
              ExpansionTile(
                key: const Key('run-steps'),
                tilePadding: EdgeInsets.zero,
                title: Text('Steps', style: t.titleSmall),
                children: [
                  for (final s in run.steps)
                    ListTile(
                      key: Key('run-step-${s.label}'),
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(_stepIcon(s.status), size: 20),
                      title: Text(s.label),
                      subtitle: Text(
                        s.tokens > 0
                            ? '${s.status.replaceAll('-', ' ')} · ${costText(s.costUsd)} · ${tokensText(s.tokens)} tokens'
                            : s.status.replaceAll('-', ' '),
                        style: t.bodySmall,
                      ),
                      trailing: (run.snapshot != null && s.changed.isNotEmpty) || s.sessions.isNotEmpty
                          ? const Icon(Icons.chevron_right, size: 20)
                          : null,
                      onTap: (run.snapshot != null && s.changed.isNotEmpty) || s.sessions.isNotEmpty
                          ? () => _stepSheet(run, s)
                          : null,
                    ),
                ],
              ),
          ],
        ),
      ),
    );
  }

  List<Widget> _planList(BuildContext context, RunState? run, bool up) {
    final t = Theme.of(context).textTheme;
    final plans = _plans;
    if (plans == null) {
      if (_plansError != null) return [_note(context, 'Plans could not be read', _plansError!)];
      if (_loadingPlans) {
        return const [
          Padding(
            padding: EdgeInsets.all(Space.s6),
            child: Center(child: CircularProgressIndicator()),
          ),
        ];
      }
      return [_note(context, 'Not connected', 'The plans show when this computer can be reached.')];
    }
    if (plans.isEmpty) {
      return [
        _note(context, 'No plans yet', 'A plan is a Markdown file named like PLAN.md or TODO.md with - [ ] steps.'),
      ];
    }
    final running = run?.running == true;
    return [
      for (final plan in plans)
        ListTile(
          key: Key('plan-${plan.path}'),
          leading: const Icon(Icons.checklist),
          title: Text(_planName(plan.path)),
          subtitle: Text(
            [if (plan.path != _planName(plan.path)) plan.path, '${plan.done} of ${plan.steps.length} done'].join(' · '),
            style: t.bodySmall,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
          trailing: running || (_canResume(run) && run?.file == plan.path) || plan.done == plan.steps.length
              ? null
              : TextButton(
                  key: Key('start-${plan.path}'),
                  onPressed: up && !_busy ? () => _start(plan.path) : null,
                  child: const Text('Start'),
                ),
        ),
    ];
  }
}
