// The app's shell: four tabs at the bottom (Machines, Runs, Inbox, Chat), the Account sheet (jagnar.com sign-in) and
// the About sheet. Machines lists your devices on the Jagnar account (no pairing; PLAN-ACCOUNT-DEVICES 8) and then
// the other people's machines this phone paired with, with how each is reached; picking one shows its projects, and the
// project picked is what Runs works on: its plans and its run, live. Inbox gathers every paired computer's Inbox, with
// the questions waiting counted on its tab. Chat lists the picked project's chats with the computer's agent and
// opens one live, or a new one. A tapped push opens the Inbox at its item.

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'src/chat.dart';
import 'src/devices.dart';
import 'src/inbox.dart';
import 'src/inbox_screen.dart';
import 'src/links.dart';
import 'src/lock.dart';
import 'src/machines.dart';
import 'src/pairing.dart';
import 'src/projects.dart';
import 'src/push.dart';
import 'src/question_bubble.dart';
import 'src/runs.dart';
import 'src/rust/api/devices.dart' show DeviceAsk;
import 'src/rust/api/machines.dart' show PairedMachine;
import 'src/signin.dart';
import 'theme.dart';

class JagnarApp extends StatelessWidget {
  const JagnarApp({
    super.key,
    required this.coreVersion,
    required this.account,
    required this.machines,
    this.links,
    this.scanner,
    this.lock,
    this.push,
    this.devices,
  });

  /// The Rust core's answer to "which version are you" (the app's first proof the core is there).
  final String coreVersion;
  final Account account;
  final Machines machines;

  /// The links to the machines (tests give their own; null: through the core).
  final Links? links;

  /// The camera view for pairing (tests give their own; null: the camera).
  final ScannerView? scanner;

  /// The app lock (null: none, and no Settings).
  final AppLock? lock;

  /// Push notifications (null: none).
  final Push? push;

  /// The account's devices (null: none shown, only pairings).
  final YourDevices? devices;

  @override
  Widget build(BuildContext context) {
    final lock = this.lock;
    return MaterialApp(
      title: 'Jagnar',
      debugShowCheckedModeBanner: false,
      theme: jagnarTheme(Brightness.light),
      darkTheme: jagnarTheme(Brightness.dark),
      themeMode: ThemeMode.system,
      builder: lock == null ? null : (context, child) => LockGate(lock: lock, child: child!),
      home: Shell(
        coreVersion: coreVersion,
        account: account,
        machines: machines,
        links: links,
        scanner: scanner,
        lock: lock,
        push: push,
        devices: devices,
      ),
    );
  }
}

/// One bottom tab.
class _Tab {
  const _Tab(this.label, this.icon, this.selectedIcon, this.emptyTitle, this.emptyText);
  final String label;
  final IconData icon;
  final IconData selectedIcon;
  final String emptyTitle;
  final String emptyText;
}

const _tabs = [
  _Tab(
    'Machines',
    Icons.computer_outlined,
    Icons.computer,
    'No computers yet',
    'Pair this phone with one of your Jagnar computers, and it shows here.',
  ),
  _Tab(
    'Runs',
    Icons.play_circle_outline,
    Icons.play_circle,
    'No runs to show',
    'Pick a computer and a project in Machines to follow its plans and runs.',
  ),
  _Tab(
    'Inbox',
    Icons.inbox_outlined,
    Icons.inbox,
    'Nothing needs you',
    'Questions from your runs and agents show here.',
  ),
  _Tab(
    'Chat',
    Icons.chat_bubble_outline,
    Icons.chat_bubble,
    'No chat open',
    'Pick a computer and a project in Machines to talk with its agent.',
  ),
];

class Shell extends StatefulWidget {
  const Shell({
    super.key,
    required this.coreVersion,
    required this.account,
    required this.machines,
    this.links,
    this.scanner,
    this.lock,
    this.push,
    this.devices,
  });
  final String coreVersion;
  final Account account;
  final Machines machines;
  final Links? links;
  final ScannerView? scanner;
  final AppLock? lock;
  final Push? push;
  final YourDevices? devices;

  @override
  State<Shell> createState() => _ShellState();
}

class _ShellState extends State<Shell> with WidgetsBindingObserver {
  int _tab = 0;
  late final Links _links = widget.links ?? Links();
  late final Inbox _inbox = Inbox(_links);
  Picked? _picked;

  /// Opens a run's question in its run screen's bubble (a tapped push).
  final _questions = QuestionOpener();
  final _pushSubs = <StreamSubscription<Object?>>[];

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    widget.machines.addListener(_machinesChanged);
    _links.onHost = widget.machines.nameFromHost;
    if (widget.devices != null) _links.onMachineId = widget.machines.noteMachineId;
    _machinesChanged();
    widget.devices?.addListener(_devicesChanged);
    widget.account.addListener(_accountChanged);
    widget.devices?.keepLooking();
    final push = widget.push;
    if (push != null) {
      if (push.token.isNotEmpty) _links.setPushToken(push.token);
      _pushSubs.add(push.tokens.listen(_links.setPushToken));
      _pushSubs.add(push.taps.listen(_openTap));
    }
  }

  /// A tapped push: the Inbox tab, and the item's page once the item is there (its computer's Inbox may still be
  /// coming over the link; after 20 s the Inbox alone stays).
  Future<void> _openTap(PushTap t) async {
    if (!mounted) return;
    setState(() => _tab = 2);
    if (t.item.isEmpty) return;
    InboxItem? find() => _inbox.items.where((i) => i.id == t.item && i.machineId == t.machine).firstOrNull;
    var item = find();
    if (item == null) {
      final found = Completer<InboxItem?>();
      void look() {
        final i = find();
        if (i != null && !found.isCompleted) found.complete(i);
      }

      _inbox.addListener(look);
      item = await found.future.timeout(const Duration(seconds: 20), onTimeout: () => null);
      _inbox.removeListener(look);
    }
    if (item == null || !mounted) return;
    final open = item;
    if (await _openInRun(open) || !mounted) return;
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => InboxItemScreen(inbox: _inbox, item: open),
      ),
    );
  }

  /// A run's question opens on its run screen, in the question bubble (its project picked); false: not a run's
  /// question, or its project could not be found.
  Future<bool> _openInRun(InboxItem i) async {
    final pid = i.projectId;
    if (i.form?.runCard != true || pid == null || pid.isEmpty) return false;
    final m = widget.machines.value.where((m) => m.id == i.machineId).firstOrNull;
    if (m == null) return false;
    var project = _picked?.machine.id == m.id && _picked?.project.id == pid ? _picked!.project : null;
    if (project == null) {
      try {
        project = (await _links.projects(m.id)).where((p) => p.id == pid).firstOrNull;
      } catch (_) {
        return false;
      }
    }
    if (project == null || !mounted) return false;
    final picked = project;
    _questions.open(i);
    setState(() {
      _picked = Picked(m, picked);
      _tab = 1;
    });
    return true;
  }

  @override
  void dispose() {
    for (final s in _pushSubs) {
      s.cancel();
    }
    WidgetsBinding.instance.removeObserver(this);
    widget.machines.removeListener(_machinesChanged);
    widget.devices?.removeListener(_devicesChanged);
    widget.devices?.toBackground();
    widget.account.removeListener(_accountChanged);
    _inbox.dispose();
    _questions.dispose();
    if (widget.links == null) _links.dispose();
    super.dispose();
  }

  /// A machine paired or forgotten: its link opened or closed; a forgotten machine's project is no longer picked.
  void _machinesChanged() {
    final list = widget.machines.value;
    _links.keepUp(list);
    _inbox.keep(list);
    if (_picked != null && !list.any((m) => m.id == _picked!.machine.id)) setState(() => _picked = null);
  }

  /// The account's devices changed (a look, a Yes): the computers that open with no pairing join the list.
  void _devicesChanged() {
    final d = widget.devices;
    if (d != null) widget.machines.setYours(d.machines, d.machineIds);
  }

  /// Signed out: the account's devices leave the list.
  void _accountChanged() {
    if (widget.account.value is SignedOut) widget.devices?.clear();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    switch (state) {
      case AppLifecycleState.resumed:
        _links.toFront(widget.machines.value);
        final account = widget.account.value;
        if (account is SignedInAs || account is Unreached) widget.devices?.toFront();
        if (account is Unreached) widget.account.refresh();
      case AppLifecycleState.paused || AppLifecycleState.hidden:
        _links.toBackground();
        widget.devices?.toBackground();
      default:
    }
  }

  /// The owner answered a new device's card on the phone.
  Future<void> _answerDevice(DeviceAsk ask, bool yes) async {
    final why = await widget.devices?.answer(ask, yes);
    if (why == null || !mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(why)));
  }

  Future<void> _pair() async {
    final m = await openPairing(context, widget.machines, scanner: widget.scanner);
    if (m == null || !mounted) return;
    ScaffoldMessenger.of(context)
        .showSnackBar(SnackBar(content: Text('Paired with ${m.name.isEmpty ? 'the computer' : m.name}.')));
  }

  Future<void> _open(PairedMachine m) async {
    final s = _links.stateOf(m.id);
    if (s.unpaired) return _forget(m);
    if (s.road == Road.offline) _links.connect(m);
    final picked = _picked?.machine.id == m.id ? _picked!.project.id : null;
    final p = await openProjects(context, m, _links, picked: picked);
    if (p == null || !mounted) return;
    setState(() {
      _picked = Picked(m, p);
      _tab = 1;
    });
  }

  /// A computer that removed this phone: forgotten here, so it can be paired anew.
  Future<void> _forget(PairedMachine m) async {
    final name = m.name.isEmpty ? 'This computer' : m.name;
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Forget $name?'),
        content: Text('$name removed this phone from its paired devices. Forget it here, then pair again to reach it.'),
        actions: [
          TextButton(onPressed: () => Navigator.of(context).pop(false), child: const Text('Keep')),
          FilledButton(
            key: const Key('forget-machine'),
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Forget'),
          ),
        ],
      ),
    );
    if (yes == true) await widget.machines.forget(m);
  }

  Widget _runs() {
    final p = _picked;
    if (p == null) return EmptyState(title: _tabs[1].emptyTitle, text: _tabs[1].emptyText);
    return RunsScreen(
      key: ValueKey('${p.machine.id}/${p.project.id}'),
      picked: p,
      links: _links,
      inbox: _inbox,
      opener: _questions,
    );
  }

  Widget _chats() {
    final p = _picked;
    if (p == null) return EmptyState(title: _tabs[3].emptyTitle, text: _tabs[3].emptyText);
    return ChatsScreen(key: ValueKey('chats ${p.machine.id}/${p.project.id}'), picked: p, links: _links);
  }

  @override
  Widget build(BuildContext context) {
    final tab = _tabs[_tab];
    return Scaffold(
      floatingActionButton: _tab == 0
          ? FloatingActionButton.extended(
              key: const Key('pair-a-computer'),
              onPressed: _pair,
              icon: const Icon(Icons.qr_code_scanner),
              label: const Text('Pair a computer'),
            )
          : null,
      appBar: AppBar(
        title: Text(tab.label),
        actions: [
          ValueListenableBuilder(
            valueListenable: widget.account,
            builder: (context, state, _) => IconButton(
              key: const Key('account-button'),
              tooltip: 'Account',
              icon: Icon(state is SignedInAs ? Icons.account_circle : Icons.account_circle_outlined),
              onPressed: () => showAccount(context, widget.account),
            ),
          ),
          if (widget.lock != null)
            IconButton(
              key: const Key('settings-button'),
              tooltip: 'Settings',
              icon: const Icon(Icons.settings_outlined),
              onPressed: () => showSettings(context, widget.lock!),
            ),
          IconButton(
            tooltip: 'About Jagnar',
            icon: const Icon(Icons.info_outline),
            onPressed: () => showAbout(context, widget.coreVersion),
          ),
        ],
      ),
      body: IndexedStack(
        index: _tab,
        children: [
          MachineList(
            machines: widget.machines,
            links: _links,
            devices: widget.devices,
            onAnswer: _answerDevice,
            onOpen: _open,
            empty: EmptyState(title: _tabs[0].emptyTitle, text: _tabs[0].emptyText),
          ),
          _runs(),
          InboxScreen(
            inbox: _inbox,
            empty: EmptyState(title: _tabs[2].emptyTitle, text: _tabs[2].emptyText),
          ),
          _chats(),
        ],
      ),
      bottomNavigationBar: ListenableBuilder(
        listenable: _inbox,
        builder: (context, _) {
          final waiting = _inbox.waiting;
          Widget badged(int n, Widget icon) =>
              n == 2 && waiting > 0 ? Badge(key: const Key('inbox-badge'), label: Text('$waiting'), child: icon) : icon;
          return NavigationBar(
            selectedIndex: _tab,
            onDestinationSelected: (i) => setState(() => _tab = i),
            destinations: [
              for (final (n, t) in _tabs.indexed)
                NavigationDestination(
                  icon: badged(n, Icon(t.icon)),
                  selectedIcon: badged(n, Icon(t.selectedIcon)),
                  label: t.label,
                ),
            ],
          );
        },
      ),
    );
  }
}

/// Your devices on the account first, then the machines this phone paired with (other people's), with how each is
/// reached now; tapping one opens its projects. Above them: this phone's code while it waits for a computer's Yes,
/// and a card for each new device waiting for a Yes here.
class MachineList extends StatelessWidget {
  const MachineList({
    super.key,
    required this.machines,
    required this.links,
    required this.onOpen,
    required this.empty,
    this.devices,
    this.onAnswer,
  });
  final Machines machines;
  final Links links;
  final void Function(PairedMachine) onOpen;
  final Widget empty;
  final YourDevices? devices;
  final void Function(DeviceAsk ask, bool yes)? onAnswer;

  @override
  Widget build(BuildContext context) {
    final devices = this.devices;
    return ListenableBuilder(
      listenable: Listenable.merge([machines, links, ?devices]),
      builder: (context, _) {
        final list = machines.value;
        final t = Theme.of(context).textTheme;
        final top = <Widget>[
          if (devices != null && devices.waitingCode.isNotEmpty)
            Card(
              key: const Key('device-waiting'),
              margin: const EdgeInsets.all(Space.s3),
              child: Padding(
                padding: const EdgeInsets.all(Space.s4),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text('Approve this phone from one of your computers', style: t.titleMedium),
                    const SizedBox(height: Space.s2),
                    Text(
                      'This phone is signed in to your Jagnar account but cannot reach your computers yet. One of them '
                      'shows a card for it: say Yes there if it shows the code ${devices.waitingCode}.',
                      style: t.bodyMedium,
                    ),
                  ],
                ),
              ),
            ),
          if (devices != null)
            for (final a in devices.asks)
              Card(
                key: Key('device-ask-${a.id}'),
                margin: const EdgeInsets.all(Space.s3),
                child: Padding(
                  padding: const EdgeInsets.all(Space.s4),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        '${a.name.isEmpty ? 'A new device' : a.name} signed in. Let it reach your other machines?',
                        style: t.titleMedium,
                      ),
                      const SizedBox(height: Space.s2),
                      Text(
                        'Say Yes only if it shows the code ${a.code}. No leaves it out (it stays signed in until you '
                        'sign it out on jagnar.com).',
                        style: t.bodyMedium,
                      ),
                      const SizedBox(height: Space.s3),
                      Row(
                        mainAxisAlignment: MainAxisAlignment.end,
                        children: [
                          TextButton(
                            key: Key('device-no-${a.id}'),
                            onPressed: () => onAnswer?.call(a, false),
                            child: const Text('No'),
                          ),
                          const SizedBox(width: Space.s2),
                          FilledButton(
                            key: Key('device-yes-${a.id}'),
                            onPressed: () => onAnswer?.call(a, true),
                            child: const Text('Yes, let it in'),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
        ];
        if (devices?.why != null) {
          top.add(
            Padding(
              key: const Key('devices-why'),
              padding: const EdgeInsets.fromLTRB(Space.edge, Space.s3, Space.edge, 0),
              child: Text(
                'Your device list could not be updated just now. Trying again.',
                style: t.bodySmall?.copyWith(color: Theme.of(context).colorScheme.error),
              ),
            ),
          );
        }
        if (list.isEmpty && top.isEmpty) return empty;
        final mine = [
          for (final m in list)
            if (machines.isYours(m.id)) m,
        ];
        final others = [
          for (final m in list)
            if (!machines.isYours(m.id)) m,
        ];
        Widget header(String text, String key) => Padding(
          key: Key(key),
          padding: const EdgeInsets.fromLTRB(Space.edge, Space.s4, Space.edge, Space.s1),
          child: Text(text, style: t.labelLarge),
        );
        return ListView(
          children: [
            ...top,
            if (mine.isNotEmpty) header('Your devices', 'your-devices'),
            for (final m in mine) _tile(context, m),
            if (mine.isNotEmpty && others.isNotEmpty) header("Other people's machines", 'other-machines'),
            for (final m in others) _tile(context, m),
          ],
        );
      },
    );
  }

  Widget _tile(BuildContext context, PairedMachine m) {
    return ListTile(
      key: Key('machine-${m.id}'),
      leading: const Icon(Icons.computer),
      title: Text(m.name.isEmpty ? 'Unnamed computer' : m.name),
      subtitle: Row(
        children: [
          RoadDot(links.stateOf(m.id)),
          const SizedBox(width: Space.s2),
          Expanded(
            child: Text(
              roadText(links.stateOf(m.id)),
              key: Key('road-${m.id}'),
              style: Theme.of(context).textTheme.bodySmall,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
      trailing: const Icon(Icons.chevron_right),
      onTap: () => onOpen(m),
    );
  }
}

/// The Account sheet: who is signed in to jagnar.com, signing in and out.
Future<void> showAccount(BuildContext context, Account account) {
  return showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    builder: (context) {
      final t = Theme.of(context).textTheme;
      return SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(Space.edge, 0, Space.edge, Space.s6),
          child: ValueListenableBuilder<SignInState>(
            valueListenable: account,
            builder: (context, state, _) {
              final children = <Widget>[Text('Jagnar account', style: t.titleLarge), const SizedBox(height: Space.s3)];
              switch (state) {
                case SignedInAs(:final who):
                  children.addAll([
                    Text(
                      who.name.isEmpty ? 'Signed in' : who.name,
                      key: const Key('account-name'),
                      style: t.titleMedium,
                    ),
                    if (who.email.isNotEmpty) Text(who.email, style: t.bodySmall),
                    const SizedBox(height: Space.s4),
                    OutlinedButton(onPressed: account.signOut, child: const Text('Sign out')),
                  ]);
                case Unreached(:final why):
                  children.addAll([
                    Text('Signed in. jagnar.com could not be reached just now.', style: t.bodyMedium),
                    Text(why, style: t.bodySmall),
                    const SizedBox(height: Space.s4),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        FilledButton(onPressed: account.refresh, child: const Text('Try again')),
                        const SizedBox(width: Space.s3),
                        OutlinedButton(onPressed: account.signOut, child: const Text('Sign out')),
                      ],
                    ),
                  ]);
                case SigningIn():
                  children.addAll([
                    const CircularProgressIndicator(),
                    const SizedBox(height: Space.s3),
                    Text('Finish signing in in the browser tab.', style: t.bodyMedium),
                  ]);
                case SignedOut(:final why):
                  children.addAll([
                    Text(
                      'Sign in to see your computers on any network.',
                      style: t.bodyMedium,
                      textAlign: TextAlign.center,
                    ),
                    if (why != null) ...[
                      const SizedBox(height: Space.s2),
                      Text(why, key: const Key('account-why'), style: t.bodySmall, textAlign: TextAlign.center),
                    ],
                    const SizedBox(height: Space.s4),
                    FilledButton(
                      key: const Key('sign-in'),
                      onPressed: account.signIn,
                      child: const Text('Sign in with jagnar.com'),
                    ),
                  ]);
              }
              return Column(mainAxisSize: MainAxisSize.min, children: children);
            },
          ),
        ),
      );
    },
  );
}

/// What a screen shows while it has nothing to show.
class EmptyState extends StatelessWidget {
  const EmptyState({super.key, required this.title, required this.text});
  final String title;
  final String text;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Center(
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
  }
}

/// The About sheet: the logo, who makes Jagnar, and the core's version.
Future<void> showAbout(BuildContext context, String coreVersion) {
  return showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    builder: (context) {
      final t = Theme.of(context).textTheme;
      return SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(Space.edge, 0, Space.edge, Space.s6),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Image.asset('assets/logo.png', width: 72, height: 72),
              const SizedBox(height: Space.s3),
              Text('Jagnar', style: t.titleLarge),
              const SizedBox(height: Space.s1),
              Text('Made by the Jagnar Team · jagnar.com', style: t.bodySmall),
              const SizedBox(height: Space.s4),
              Text('Core $coreVersion', key: const Key('core-version'), style: t.bodySmall),
            ],
          ),
        ),
      );
    },
  );
}
