// The app's shell: four tabs at the bottom (Machines, Runs, Inbox, Chat) and the About sheet. The screens behind the
// tabs come with PLAN-MOBILE steps 5 to 10; until then each tab says what it will show.

import 'package:material_ui/material_ui.dart';

import 'theme.dart';

class JagnarApp extends StatelessWidget {
  const JagnarApp({super.key, required this.coreVersion});

  /// The Rust core's answer to "which version are you" (the app's first proof the core is there).
  final String coreVersion;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Jagnar',
      debugShowCheckedModeBanner: false,
      theme: jagnarTheme(Brightness.light),
      darkTheme: jagnarTheme(Brightness.dark),
      themeMode: ThemeMode.system,
      home: Shell(coreVersion: coreVersion),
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
  const Shell({super.key, required this.coreVersion});
  final String coreVersion;

  @override
  State<Shell> createState() => _ShellState();
}

class _ShellState extends State<Shell> {
  int _tab = 0;

  @override
  Widget build(BuildContext context) {
    final tab = _tabs[_tab];
    return Scaffold(
      appBar: AppBar(
        title: Text(tab.label),
        actions: [
          IconButton(
            tooltip: 'About Jagnar',
            icon: const Icon(Icons.info_outline),
            onPressed: () => showAbout(context, widget.coreVersion),
          ),
        ],
      ),
      body: IndexedStack(
        index: _tab,
        children: [for (final t in _tabs) EmptyState(title: t.emptyTitle, text: t.emptyText)],
      ),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _tab,
        onDestinationSelected: (i) => setState(() => _tab = i),
        destinations: [
          for (final t in _tabs)
            NavigationDestination(
              icon: Icon(t.icon),
              selectedIcon: Icon(t.selectedIcon),
              label: t.label,
            ),
        ],
      ),
    );
  }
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
