// The app's shell: four tabs at the bottom (Machines, Runs, Inbox, Chat), the Account sheet (jagnar.com sign-in) and
// the About sheet. Machines lists the kept pairings; the other screens come with PLAN-MOBILE steps 5 to 10, and until
// then each tab says what it will show.

import 'package:material_ui/material_ui.dart';

import 'src/machines.dart';
import 'src/pairing.dart';
import 'src/rust/api/machines.dart' show PairedMachine;
import 'src/signin.dart';
import 'theme.dart';

class JagnarApp extends StatelessWidget {
  const JagnarApp({super.key, required this.coreVersion, required this.account, required this.machines, this.scanner});

  /// The Rust core's answer to "which version are you" (the app's first proof the core is there).
  final String coreVersion;
  final Account account;
  final Machines machines;

  /// The camera view for pairing (tests give their own; null: the camera).
  final ScannerView? scanner;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Jagnar',
      debugShowCheckedModeBanner: false,
      theme: jagnarTheme(Brightness.light),
      darkTheme: jagnarTheme(Brightness.dark),
      themeMode: ThemeMode.system,
      home: Shell(coreVersion: coreVersion, account: account, machines: machines, scanner: scanner),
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
    'Pick a computer in Machines to talk with its agent.',
  ),
];

class Shell extends StatefulWidget {
  const Shell({super.key, required this.coreVersion, required this.account, required this.machines, this.scanner});
  final String coreVersion;
  final Account account;
  final Machines machines;
  final ScannerView? scanner;

  @override
  State<Shell> createState() => _ShellState();
}

class _ShellState extends State<Shell> {
  int _tab = 0;

  Future<void> _pair() async {
    final m = await openPairing(context, widget.machines, scanner: widget.scanner);
    if (m == null || !mounted) return;
    ScaffoldMessenger.of(context)
        .showSnackBar(SnackBar(content: Text('Paired with ${m.name.isEmpty ? 'the computer' : m.name}.')));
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
            empty: EmptyState(title: _tabs[0].emptyTitle, text: _tabs[0].emptyText),
          ),
          for (final t in _tabs.skip(1)) EmptyState(title: t.emptyTitle, text: t.emptyText),
        ],
      ),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _tab,
        onDestinationSelected: (i) => setState(() => _tab = i),
        destinations: [
          for (final t in _tabs)
            NavigationDestination(icon: Icon(t.icon), selectedIcon: Icon(t.selectedIcon), label: t.label),
        ],
      ),
    );
  }
}

/// The paired machines kept on this phone (picking one comes with step 6).
class MachineList extends StatelessWidget {
  const MachineList({super.key, required this.machines, required this.empty});
  final Machines machines;
  final Widget empty;

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<List<PairedMachine>>(
      valueListenable: machines,
      builder: (context, list, _) {
        if (list.isEmpty) return empty;
        return ListView(
          children: [
            for (final m in list)
              ListTile(
                key: Key('machine-${m.id}'),
                leading: const Icon(Icons.computer),
                title: Text(m.name.isEmpty ? 'Unnamed computer' : m.name),
                subtitle: Text(
                  m.relay.isEmpty ? 'Jagnar relay' : m.relay,
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
          ],
        );
      },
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
