// A machine's projects (PLAN-MOBILE step 6): opened from Machines; shows how the machine is reached, lists its
// projects from its master, and picking one makes it the project Runs and Chat work on.

import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'links.dart';
import 'rust/api/machines.dart' show PairedMachine;

/// How a link's state reads on screen.
String roadText(LinkState s) => switch (s.road) {
  Road.direct => 'On this network',
  Road.relay => 'Through the relay',
  _ when s.reconnecting => 'Reconnecting…',
  Road.connecting => 'Connecting…',
  Road.offline when s.unpaired => 'This computer removed this phone. Forget it here and pair again.',
  Road.offline => s.why == null ? 'Not reachable' : 'Not reachable: ${s.why}',
};

/// A small coloured mark for a link's state.
class RoadDot extends StatelessWidget {
  const RoadDot(this.state, {super.key});
  final LinkState state;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final color = switch (state.road) {
      Road.direct || Road.relay => Colors.green.shade600,
      Road.connecting => c.outline,
      Road.offline when state.reconnecting => c.outline,
      Road.offline => c.error,
    };
    return Container(
      width: 10,
      height: 10,
      decoration: BoxDecoration(color: color, shape: BoxShape.circle),
    );
  }
}

class ProjectsScreen extends StatefulWidget {
  const ProjectsScreen({super.key, required this.machine, required this.links, this.picked});
  final PairedMachine machine;
  final Links links;

  /// The project picked now, if it is on this machine (shown ticked).
  final String? picked;

  @override
  State<ProjectsScreen> createState() => _ProjectsScreenState();
}

class _ProjectsScreenState extends State<ProjectsScreen> {
  List<Project>? _projects;
  String? _error;
  bool _loading = false;
  bool _wasUp = false;

  String get _id => widget.machine.id;

  @override
  void initState() {
    super.initState();
    widget.links.addListener(_changed);
    _changed();
  }

  @override
  void dispose() {
    widget.links.removeListener(_changed);
    super.dispose();
  }

  /// Loads the list when the link comes up (and again whenever it comes back).
  void _changed() {
    final up = widget.links.stateOf(_id).up;
    if (up && !_wasUp) _load();
    _wasUp = up;
    if (mounted) setState(() {});
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final list = await widget.links.projects(_id);
      if (!mounted) return;
      setState(() => _projects = list);
    } catch (e) {
      if (!mounted) return;
      setState(() => _error = '$e');
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final state = widget.links.stateOf(_id);
    final name = widget.machine.name.isEmpty ? 'Unnamed computer' : widget.machine.name;
    return Scaffold(
      appBar: AppBar(title: Text(name)),
      body: Column(
        children: [
          ListTile(
            key: const Key('machine-road'),
            leading: RoadDot(state),
            title: Text(roadText(state), style: t.bodyMedium),
            trailing: state.road == Road.offline
                ? TextButton(
                    key: const Key('try-again'),
                    onPressed: () => widget.links.connect(widget.machine),
                    child: const Text('Try again'),
                  )
                : null,
          ),
          const Divider(height: 1),
          Expanded(child: _list(context, state)),
        ],
      ),
    );
  }

  Widget _list(BuildContext context, LinkState state) {
    final t = Theme.of(context).textTheme;
    final projects = _projects;
    Widget note(String title, String text) => Center(
      child: Padding(
        padding: const EdgeInsets.all(Space.s8),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(title, style: t.titleMedium, textAlign: TextAlign.center),
            const SizedBox(height: Space.s2),
            Text(text, style: t.bodySmall, textAlign: TextAlign.center),
          ],
        ),
      ),
    );
    if (projects == null) {
      final why = widget.links.codeNeeded(_id);
      if (why != null && state.up) {
        return GuardCodeBox(why: guardWhy(why), send: (code) => widget.links.sendCode(_id, code), opened: _load);
      }
      if (_error != null) {
        return Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            note('Projects could not be read', _error!),
            OutlinedButton(onPressed: state.up ? _load : null, child: const Text('Try again')),
          ],
        );
      }
      if (_loading || state.road == Road.connecting || state.reconnecting) {
        return const Center(child: CircularProgressIndicator());
      }
      return note('Not connected', 'The projects show when this computer can be reached.');
    }
    if (projects.isEmpty) {
      return note('No projects yet', 'Add a project on the computer, and it shows here.');
    }
    return RefreshIndicator(
      onRefresh: state.up ? _load : () async {},
      child: ListView(
        children: [
          for (final p in projects)
            ListTile(
              key: Key('project-${p.id}'),
              enabled: !p.missing,
              leading: const Icon(Icons.folder_outlined),
              title: Text(p.name.isEmpty ? p.path : p.name),
              subtitle: Text(p.missing ? 'Folder not found on the computer' : p.path, style: t.bodySmall),
              trailing: p.id == widget.picked ? const Icon(Icons.check) : null,
              onTap: () => Navigator.of(context).pop(p),
            ),
        ],
      ),
    );
  }
}

/// Opens a machine's projects; gives the project picked, if any.
Future<Project?> openProjects(BuildContext context, PairedMachine m, Links links, {String? picked}) =>
    Navigator.of(context).push<Project>(
      MaterialPageRoute(
        builder: (_) => ProjectsScreen(machine: m, links: links, picked: picked),
      ),
    );

/// PLAN-ACCOUNT-DEVICES 18: a guarded computer asks for the code from the authenticator app before it opens.
class GuardCodeBox extends StatefulWidget {
  const GuardCodeBox({super.key, required this.why, required this.send, required this.opened});

  final String why;
  final Future<void> Function(String code) send;
  final VoidCallback opened;

  @override
  State<GuardCodeBox> createState() => _GuardCodeBoxState();
}

class _GuardCodeBoxState extends State<GuardCodeBox> {
  final _code = TextEditingController();
  bool _busy = false;
  String? _error;

  bool get _ready => RegExp(r'^\d{6}$').hasMatch(_code.text.replaceAll(RegExp(r'\s'), ''));

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  Future<void> _send() async {
    if (!_ready || _busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.send(_code.text);
      if (mounted) widget.opened();
    } catch (e) {
      if (mounted) setState(() => _error = guardWhy('$e'));
    } finally {
      _code.clear();
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(Space.s8),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text('This computer asks for your code', style: t.titleMedium, textAlign: TextAlign.center),
            const SizedBox(height: Space.s2),
            Text(_error ?? widget.why, key: const Key('guard-why'), style: t.bodySmall, textAlign: TextAlign.center),
            const SizedBox(height: Space.s4),
            SizedBox(
              width: 180,
              child: TextField(
                key: const Key('guard-code'),
                controller: _code,
                keyboardType: TextInputType.number,
                autofillHints: const [AutofillHints.oneTimeCode],
                maxLength: 7,
                textAlign: TextAlign.center,
                decoration: const InputDecoration(hintText: '6-digit code', counterText: ''),
                onChanged: (_) => setState(() {}),
                onSubmitted: (_) => _send(),
              ),
            ),
            const SizedBox(height: Space.s2),
            FilledButton(
              key: const Key('guard-open'),
              onPressed: _ready && !_busy ? _send : null,
              child: Text(_busy ? 'Opening…' : 'Open'),
            ),
          ],
        ),
      ),
    );
  }
}
