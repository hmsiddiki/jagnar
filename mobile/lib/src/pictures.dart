// Pictures from a run on the phone (PLAN-MOBILE step 9): the pictures the agent's tools took in a step's sessions (a
// look at the screen, the test browser's screenshots), listed by step, and the test browser as it is now; one opens
// full screen with pinch zoom.

import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';

import 'links.dart';

/// A session of a step, named for the list ("3. Runs, try 2").
class StepSession {
  const StepSession(this.label, this.sessionId);
  final String label;
  final String sessionId;
}

/// A picture a tool gave in a session (the master's `agent_session_pictures`).
class ToolPicture {
  const ToolPicture(this.session, this.n, this.tool, this.at);
  final StepSession session;
  final int n;
  final String tool;

  /// Seconds since 1970; 0 when not kept.
  final int at;
}

List<ToolPicture> parsePictures(StepSession s, Object? json) => [
  for (final p in (json as List? ?? const []))
    if (p is Map<String, dynamic>)
      ToolPicture(s, (p['n'] as num?)?.toInt() ?? 0, p['tool'] as String? ?? '', (p['at'] as num?)?.toInt() ?? 0),
];

/// What a tool's picture is, in words.
String toolText(String tool) => switch (tool) {
  'screen_look' => 'A look at the screen',
  'browser_screenshot' => 'Test browser screenshot',
  '' => 'Picture',
  _ => tool.replaceAll('_', ' '),
};

/// "14:05" for a picture of today, else "7 Dec 14:05".
String pictureTime(int at, {DateTime? now}) {
  if (at <= 0) return '';
  final t = DateTime.fromMillisecondsSinceEpoch(at * 1000);
  final today = now ?? DateTime.now();
  String two(int n) => n.toString().padLeft(2, '0');
  final clock = '${two(t.hour)}:${two(t.minute)}';
  if (t.year == today.year && t.month == today.month && t.day == today.day) return clock;
  const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  return '${t.day} ${months[t.month - 1]} $clock';
}

/// The bytes of a data address ("data:image/png;base64,…"); null when it is not a picture.
Uint8List? pictureBytes(Object? dataUrl) {
  if (dataUrl is! String || !dataUrl.startsWith('data:image/')) return null;
  try {
    return UriData.parse(dataUrl).contentAsBytes();
  } catch (_) {
    return null;
  }
}

/// The pictures of a run's (or a step's) sessions, newest step first; the test browser as it is now on top.
class PicturesScreen extends StatefulWidget {
  const PicturesScreen({
    super.key,
    required this.links,
    required this.machineId,
    required this.sessions,
    required this.title,
  });
  final Links links;
  final String machineId;

  /// Oldest first, as the run tried them.
  final List<StepSession> sessions;
  final String title;

  @override
  State<PicturesScreen> createState() => _PicturesScreenState();
}

class _PicturesScreenState extends State<PicturesScreen> {
  List<ToolPicture>? _pictures;
  String? _error;

  /// The test browser of the newest session as it is now, when it has a picture.
  bool _browserNow = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() => _error = null);
    try {
      final all = <ToolPicture>[];
      for (final s in widget.sessions) {
        all.addAll(
          parsePictures(
            s,
            await widget.links.call(widget.machineId, 'agent_session_pictures', {'sessionId': s.sessionId}),
          ),
        );
      }
      var now = false;
      if (widget.sessions.isNotEmpty) {
        try {
          final shot = await widget.links.call(widget.machineId, 'browser_agent_shot', {
            'sessionId': widget.sessions.last.sessionId,
          });
          now = pictureBytes(shot) != null;
        } catch (_) {
          // "No screenshot yet.": the session never used the test browser.
        }
      }
      if (!mounted) return;
      setState(() {
        _pictures = all.reversed.toList();
        _browserNow = now;
      });
    } catch (e) {
      if (mounted) setState(() => _error = '$e');
    }
  }

  void _open(String title, String cmd, Map<String, Object?> args) => Navigator.of(context).push(
    MaterialPageRoute<void>(
      builder: (_) => PictureScreen(title: title, load: () => widget.links.call(widget.machineId, cmd, args)),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final pictures = _pictures;
    final Widget body;
    if (_error != null) {
      body = ListView(
        children: [
          ListTile(
            key: const Key('pictures-error'),
            title: const Text('The pictures could not be read'),
            subtitle: Text(_error!),
          ),
        ],
      );
    } else if (pictures == null) {
      body = const Center(child: CircularProgressIndicator());
    } else if (pictures.isEmpty && !_browserNow) {
      body = ListView(
        children: const [
          ListTile(
            key: Key('pictures-none'),
            title: Text('No pictures'),
            subtitle: Text('Pictures show here when the agent looks at the screen or takes a test browser screenshot.'),
          ),
        ],
      );
    } else {
      body = ListView(
        key: const Key('pictures-list'),
        children: [
          if (_browserNow)
            ListTile(
              key: const Key('picture-browser-now'),
              leading: const Icon(Icons.web),
              title: const Text('The test browser now'),
              subtitle: Text(widget.sessions.last.label, style: t.bodySmall),
              onTap: () =>
                  _open('The test browser now', 'browser_agent_shot', {'sessionId': widget.sessions.last.sessionId}),
            ),
          for (final p in pictures)
            ListTile(
              key: Key('picture-${p.session.sessionId}-${p.n}'),
              leading: Icon(p.tool == 'screen_look' ? Icons.desktop_windows_outlined : Icons.image_outlined),
              title: Text(toolText(p.tool)),
              subtitle: Text(
                [p.session.label, if (pictureTime(p.at).isNotEmpty) pictureTime(p.at)].join(' · '),
                style: t.bodySmall,
              ),
              onTap: () =>
                  _open(toolText(p.tool), 'agent_session_picture', {'sessionId': p.session.sessionId, 'n': p.n}),
            ),
        ],
      );
    }
    return Scaffold(
      appBar: AppBar(title: Text(widget.title)),
      body: RefreshIndicator(onRefresh: _load, child: body),
    );
  }
}

/// One picture, full screen, with pinch zoom (double tap: zoom in, again: back).
class PictureScreen extends StatefulWidget {
  const PictureScreen({super.key, required this.title, required this.load});
  final String title;
  final Future<Object?> Function() load;

  @override
  State<PictureScreen> createState() => _PictureScreenState();
}

class _PictureScreenState extends State<PictureScreen> {
  Uint8List? _bytes;
  String? _error;
  final _zoom = TransformationController();
  TapDownDetails? _tap;

  @override
  void initState() {
    super.initState();
    widget
        .load()
        .then((v) {
          if (!mounted) return;
          final b = pictureBytes(v);
          setState(() => b == null ? _error = 'That is not a picture.' : _bytes = b);
        })
        .catchError((Object e) {
          if (mounted) setState(() => _error = '$e');
        });
  }

  @override
  void dispose() {
    _zoom.dispose();
    super.dispose();
  }

  void _doubleTap() {
    if (_zoom.value.getMaxScaleOnAxis() > 1.01) {
      _zoom.value = Matrix4.identity();
      return;
    }
    final at = _tap?.localPosition ?? Offset.zero;
    const k = 2.5;
    _zoom.value = Matrix4.identity()
      ..translateByDouble(-at.dx * (k - 1), -at.dy * (k - 1), 0, 1)
      ..scaleByDouble(k, k, 1, 1);
  }

  @override
  Widget build(BuildContext context) {
    final bytes = _bytes;
    return Scaffold(
      backgroundColor: Colors.black,
      appBar: AppBar(title: Text(widget.title)),
      body: _error != null
          ? Center(
              child: Padding(
                padding: const EdgeInsets.all(24),
                child: Text(
                  _error!,
                  key: const Key('picture-error'),
                  style: const TextStyle(color: Colors.white),
                ),
              ),
            )
          : bytes == null
          ? const Center(child: CircularProgressIndicator())
          : GestureDetector(
              onDoubleTapDown: (d) => _tap = d,
              onDoubleTap: _doubleTap,
              child: InteractiveViewer(
                key: const Key('picture-zoom'),
                transformationController: _zoom,
                minScale: 1,
                maxScale: 8,
                child: Center(child: Image.memory(bytes, key: const Key('picture-image'), gaplessPlayback: true)),
              ),
            ),
    );
  }
}
