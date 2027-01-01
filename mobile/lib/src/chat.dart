// Chat with a master's agent (PLAN-MOBILE step 10): the picked project's chats, newest first, and one chat read live
// as the master runs it: what was said, the tools the agent used, the text as it is written, and its questions for
// permission, answered from the phone. A message goes to the master (a new chat or the next turn of this one) with
// the model and mode picked here; the master runs everything, and the window keeps showing the chat too. The phone
// follows a chat with agent_watch, beside whoever runs its turn, and follows it again whenever the link comes back.
// A long chat opens with its newest part and reads the parts above it when scrolled up to (PLAN-LIVE-VIEW step 4).
// Voice is the keyboard's own dictation for now.

import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'inbox_screen.dart' show agoText;
import 'links.dart';
import 'lock.dart' show confirmRisky;
import 'markdown.dart';
import 'projects.dart' show RoadDot, roadText;
import 'runs.dart' show costText;
import 'text_size.dart';
import 'attach.dart';
import 'read_aloud.dart';
import 'pictures.dart' show PictureScreen, pictureBytes;

/// A chat as the master keeps it.
class ChatSession {
  const ChatSession({
    required this.id,
    this.title = '',
    this.agent = 'claude-code',
    this.model = '',
    this.mode = 'default',
    this.status = 'idle',
    this.costUsd = 0,
    this.updatedAt = 0,
    this.continuesFrom,
  });
  final String id;
  final String title;
  final String agent;
  final String model;
  final String mode;

  /// running, waiting (for an approval), idle, stopped, failed or ended.
  final String status;
  final double costUsd;

  /// Seconds since 1970.
  final int updatedAt;

  /// The session this one goes on from after a chat handover: both are one chat, shown as this one.
  final String? continuesFrom;

  bool get working => status == 'running' || status == 'waiting';

  static ChatSession fromJson(Object? v) {
    final j = v is Map<String, dynamic> ? v : const <String, dynamic>{};
    return ChatSession(
      id: j['id'] as String? ?? '',
      title: j['title'] as String? ?? '',
      agent: j['agent'] as String? ?? 'claude-code',
      model: j['model'] as String? ?? '',
      mode: j['mode'] as String? ?? 'default',
      status: j['status'] as String? ?? 'idle',
      costUsd: (j['cost_usd'] as num?)?.toDouble() ?? 0,
      updatedAt: (j['updated_at'] as num?)?.toInt() ?? 0,
      continuesFrom: j['continues_from'] as String?,
    );
  }
}

/// Claude Code's current models, as the window offers them (its built-in list; the window reads the installed
/// Claude Code's own list).
const chatModels = [
  ('claude-sonnet-5-6', 'Sonnet 5.6'),
  ('claude-opus-5-6', 'Opus 5.6'),
  ('claude-haiku-5-5', 'Haiku 5.5'),
  ('claude-fable-5-2', 'Fable 5.2'),
];

/// Earlier versions the window offers under "More models": a chat on one of them still shows its name.
const _olderModels = [
  ('claude-sonnet-5-5', 'Sonnet 5.5'),
  ('claude-sonnet-5', 'Sonnet 5'),
  ('claude-opus-5-5', 'Opus 5.5'),
  ('claude-opus-5', 'Opus 5'),
  ('claude-haiku-4-5', 'Haiku 4.5'),
  ('claude-fable-5-1', 'Fable 5.1'),
  ('claude-fable-5', 'Fable 5'),
];

/// The permission modes, with the window's names.
const chatModes = [
  ('default', 'Manual', 'Asks before each edit and command.'),
  ('acceptEdits', 'Edit automatically', 'Edits files without asking; commands still ask.'),
  ('auto', 'Auto', 'Approves what passes a safety check; risky actions still ask.'),
  ('plan', 'Plan', 'Explores and presents a plan; changes nothing.'),
];

String modelName(String id) => [...chatModels, ..._olderModels].where((m) => m.$1 == id).firstOrNull?.$2 ?? id;
String modeName(String id) => chatModes.where((m) => m.$1 == id).firstOrNull?.$2 ?? id;

String statusName(String s) => switch (s) {
  'running' => 'Working',
  'waiting' => 'Waits for your answer',
  'idle' => 'Ready',
  'stopped' => 'Stopped',
  'failed' => 'Failed',
  _ => 'Ended',
};

/// One thing shown in a chat.
sealed class ChatItem {
  const ChatItem();
}

/// A message to the agent (from here, the window or a plan run).
class Said extends ChatItem {
  const Said(this.text, {this.during = false, this.images = const [], this.files = const []});
  final String text;

  /// Images sent with it: (name, the master's stored file), shown from the master's `attachment_image`.
  final List<(String, String)> images;

  /// The other files sent with it (text and code), by name.
  final List<String> files;

  /// Sent while the agent worked: it joined the task.
  final bool during;
}

class Answer extends ChatItem {
  const Answer(this.text);
  final String text;
}

/// A tool the agent used, with the part of its input that says what (a command, a file).
class ToolUse extends ChatItem {
  const ToolUse(this.id, this.name, this.detail, {this.failed = false});
  final String id;
  final String name;
  final String detail;
  final bool failed;
}

/// The agent asks to use a tool. [allowed] null: not answered yet.
class Ask extends ChatItem {
  const Ask(this.requestId, this.tool, this.detail, {this.allowed, this.job = false, this.byJob = false});
  final String requestId;
  final String tool;
  final String detail;
  final bool? allowed;

  /// A screen act's question: it can be allowed for the rest of the job.
  final bool job;

  /// Allowed by an earlier "Allow for this job".
  final bool byJob;
}

/// One of an agent's questions: its words, a short header, its options (label, what it means) and whether more than
/// one may be picked.
class AskedQuestion {
  const AskedQuestion(this.question, this.header, this.options, this.multi);
  final String question;
  final String header;
  final List<(String, String)> options;
  final bool multi;
}

/// The agent asks the owner questions (AskUserQuestion): answered with words, never with a bare Allow.
/// [answers] holds what was answered (question → answer); [done] null: not answered yet, false: turned down.
class Question extends ChatItem {
  const Question(this.requestId, this.questions, {this.done, this.answers = const {}});
  final String requestId;
  final List<AskedQuestion> questions;
  final bool? done;
  final Map<String, String> answers;
}

/// A picture the agent opened (a Read of an image), kept by the master and shown in the chat.
class Picture extends ChatItem {
  const Picture(this.name, this.file);
  final String name;
  final String file;
}

const askQuestionTool = 'AskUserQuestion';

List<AskedQuestion> askedQuestions(Object? input) {
  final qs = input is Map ? input['questions'] : null;
  if (qs is! List) return const [];
  return [
    for (final q in qs)
      if (q is Map && '${q['question'] ?? ''}'.trim().isNotEmpty)
        AskedQuestion('${q['question']}', '${q['header'] ?? ''}', [
          for (final o in (q['options'] is List ? q['options'] as List : const []))
            if (o is Map && '${o['label'] ?? ''}'.isNotEmpty) ('${o['label']}', '${o['description'] ?? ''}'),
        ], q['multiSelect'] == true),
  ];
}

/// The screen tool a chat acts with: its asked acts can be allowed for the rest of the job.
const screenActTool = 'mcp__jagnar__screen_act';

/// A line of its own: a turn stopped, a refusal by the run rules, a turn's error.
class Note extends ChatItem {
  const Note(this.text, {this.bad = false});
  final String text;
  final bool bad;
}

/// `mcp__jagnar__screen_look` → `screen_look`.
String toolName(String name) => name.startsWith('mcp__') ? name.split('__').last : name;

String toolDetail(Object? input) {
  if (input is! Map) return '';
  for (final k in ['say', 'command', 'file_path', 'path', 'pattern', 'url', 'query', 'description', 'prompt', 'site']) {
    final v = input[k];
    if (v is String && v.trim().isNotEmpty) return v.trim().split('\n').first;
  }
  return '';
}

String _text(Object? content) {
  if (content is String) return content;
  if (content is List) {
    return [
      for (final c in content)
        if (c is Map && c['type'] == 'text') '${c['text'] ?? ''}',
    ].join('\n');
  }
  return '';
}

/// How the window's chat handover request and the new session's first message start (`src/lib/agent/handover.ts`).
const chatHandoverMark = '(Jagnar: chat handover.';
const chatResumeMark = '(Jagnar: this chat goes on from an earlier session.';
const _resumeNext = "\n\nThe user's new message, which says what comes next:\n\n";
const _resumeNextEnd = '\n\nUse the note as your memory of the earlier session.';

/// The chats to list: a session another one goes on from is shown through that one, as in the window.
List<ChatSession> chatsOnly(List<ChatSession> sessions) {
  final continued = {for (final s in sessions) ?s.continuesFrom};
  return [
    for (final s in sessions)
      if (!continued.contains(s.id)) s,
  ];
}

/// Lines read at a time: a part of a chat (the master's `agent_session_page`).
const chatPartLines = 300;

/// A chat's stored lines (and the live ones after them) read as what the phone shows.
class ChatReader {
  final items = <ChatItem>[];

  /// The text being written now (stream events), until the whole message comes.
  String live = '';

  /// Turns that ended with an error say it once.
  final _seen = <String>{};

  /// Reads one line; false when it changed nothing shown.
  bool add(String line) {
    final Object? v;
    try {
      v = jsonDecode(line);
    } catch (_) {
      return false;
    }
    if (v is! Map<String, dynamic>) return false;
    final type = v['type'];
    if (type == 'stream_event') {
      final e = v['event'];
      final d = e is Map && e['type'] == 'content_block_delta' ? e['delta'] : null;
      if (d is! Map || d['type'] != 'text_delta') return false;
      live += '${d['text'] ?? ''}';
      return true;
    }
    // A stored line read again (once stored, once live) is shown once.
    if (!_seen.add(line)) return false;
    switch (type) {
      case 'jagnar_user':
        final text = '${v['text'] ?? ''}';
        if (text.startsWith(chatHandoverMark)) {
          items.add(
            const Note('Handing over to a new session: the agent finishes the edit in hand and writes a note.'),
          );
        } else if (text.startsWith(chatResumeMark)) {
          items.add(const Note('New session · context carried over'));
          // A reopened starred chat: the owner's message went in the same first turn and shows as theirs.
          final n = text.indexOf(_resumeNext);
          if (n >= 0) {
            final rest = text.substring(n + _resumeNext.length);
            final e = rest.lastIndexOf(_resumeNextEnd);
            items.add(Said((e >= 0 ? rest.substring(0, e) : rest).trim()));
          }
        } else {
          final images = <(String, String)>[
            for (final i in (v['images'] is List ? v['images'] as List : const []))
              if (i is Map && '${i['file'] ?? ''}'.isNotEmpty) ('${i['name'] ?? ''}', '${i['file']}'),
          ];
          final shown = {for (final i in images) i.$1};
          final files = <String>[
            for (final n in (v['attachments'] is List ? v['attachments'] as List : const []))
              if ('$n'.isNotEmpty && !shown.contains('$n')) '$n',
          ];
          items.add(Said(text, during: v['during'] == true, images: images, files: files));
        }
      case 'assistant':
        live = '';
        final content = v['message'] is Map ? v['message']['content'] : null;
        if (content is! List) return false;
        for (final c in content) {
          if (c is! Map) continue;
          if (c['type'] == 'text' && '${c['text'] ?? ''}'.trim().isNotEmpty) {
            items.add(Answer('${c['text']}'.trim()));
          } else if (c['type'] == 'tool_use') {
            items.add(ToolUse('${c['id'] ?? ''}', toolName('${c['name'] ?? ''}'), toolDetail(c['input'])));
          }
        }
      case 'user':
        final content = v['message'] is Map ? v['message']['content'] : null;
        if (content is! List) return false;
        var changed = false;
        for (final c in content) {
          // Pictures the agent opened, kept as files by the master: shown in the chat, on the phone too.
          if (c is Map && c['type'] == 'tool_result' && c['content'] is List) {
            final id = c['tool_use_id'];
            final i = items.lastIndexWhere((t) => t is ToolUse && t.id == id);
            final name = i >= 0 ? (items[i] as ToolUse).detail.split(RegExp(r'[\\/]')).last : '';
            for (final b in c['content'] as List) {
              final file = b is Map && b['type'] == 'image' ? '${b['file'] ?? ''}' : '';
              if (RegExp(r'^[0-9a-f]+\.(png|jpg|gif|webp)$').hasMatch(file)) {
                items.add(Picture(name.isEmpty ? file : name, file));
                changed = true;
              }
            }
          }
          if (c is Map && c['type'] == 'tool_result' && c['is_error'] == true) {
            final id = c['tool_use_id'];
            final i = items.lastIndexWhere((t) => t is ToolUse && t.id == id);
            if (i >= 0) {
              final t = items[i] as ToolUse;
              items[i] = ToolUse(t.id, t.name, t.detail, failed: true);
              changed = true;
            }
          }
        }
        return changed;
      case 'control_request':
        final r = v['request'];
        if (r is! Map || r['subtype'] != 'can_use_tool') return false;
        final asked = r['tool_name'] == askQuestionTool ? askedQuestions(r['input']) : const <AskedQuestion>[];
        if (asked.isNotEmpty) {
          items.add(Question('${v['request_id'] ?? ''}', asked));
          return true;
        }
        items.add(
          Ask(
            '${v['request_id'] ?? ''}',
            toolName('${r['tool_name'] ?? ''}'),
            toolDetail(r['input']),
            job: r['tool_name'] == screenActTool,
          ),
        );
      case 'jagnar_permission':
        final rid = v['request_id'];
        final q = items.lastIndexWhere((t) => t is Question && t.requestId == rid);
        if (q >= 0) {
          final a = items[q] as Question;
          final given = v['answers'];
          items[q] = Question(
            a.requestId,
            a.questions,
            done: v['allow'] == true,
            answers: {
              if (given is Map)
                for (final e in given.entries) '${e.key}': '${e.value}',
            },
          );
          return true;
        }
        final i = items.lastIndexWhere((t) => t is Ask && t.requestId == rid);
        if (i < 0) return false;
        final a = items[i] as Ask;
        items[i] = Ask(a.requestId, a.tool, a.detail, allowed: v['allow'] == true, job: a.job, byJob: v['job'] == true);
      case 'jagnar_interrupted':
        live = '';
        items.add(const Note('Stopped.'));
      case 'result':
        live = '';
        if (v['is_error'] != true) return false;
        final why = _text(v['result']).trim();
        items.add(Note(why.isEmpty ? 'The turn ended with an error.' : why, bad: true));
      default:
        return false;
    }
    return true;
  }

  /// Asks still open: the newest only counts while the session waits.
  bool open(Ask a, ChatSession s) => a.allowed == null && s.status == 'waiting';

  bool openQuestion(Question q, ChatSession s) => q.done == null && s.status == 'waiting';
}

/// The Chat tab: the picked project's chats, newest first; a new one with the button.
class ChatsScreen extends StatefulWidget {
  const ChatsScreen({super.key, required this.picked, required this.links, this.now});
  final Picked picked;
  final Links links;

  /// The clock (tests give their own).
  final DateTime Function()? now;

  @override
  State<ChatsScreen> createState() => _ChatsScreenState();
}

class _ChatsScreenState extends State<ChatsScreen> {
  List<ChatSession>? _chats;

  /// Each handed-over session's earlier one (its chat's parts above it).
  Map<String, String> _earlier = {};
  String? _error;
  bool _wasUp = false;

  String get _id => widget.picked.machine.id;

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

  void _changed() {
    final up = widget.links.stateOf(_id).up;
    if (up && !_wasUp) _load();
    _wasUp = up;
    if (mounted) setState(() {});
  }

  Future<void> _load() async {
    try {
      final list = await widget.links.call(_id, 'agent_sessions', {'projectId': widget.picked.project.id});
      if (!mounted) return;
      setState(() {
        final all = [for (final s in (list as List? ?? const [])) ChatSession.fromJson(s)];
        _earlier = {for (final s in all) s.id: ?s.continuesFrom};
        _chats = chatsOnly(all);
        _error = null;
      });
    } catch (e) {
      if (mounted) setState(() => _error = '$e');
    }
  }

  Future<void> _open(ChatSession? s) async {
    final chats = _chats ?? const [];
    // A new chat starts with the model and mode of the project's latest Claude Code chat.
    final last = chats.where((c) => c.agent == 'claude-code').firstOrNull;
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => ChatScreen(
          picked: widget.picked,
          links: widget.links,
          session: s,
          earlier: _earlier,
          model: s?.model ?? last?.model ?? chatModels.first.$1,
          mode: s?.mode ?? last?.mode ?? 'default',
        ),
      ),
    );
    if (mounted && widget.links.stateOf(_id).up) _load();
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final state = widget.links.stateOf(_id);
    final chats = _chats;
    final now = (widget.now ?? DateTime.now)();
    return Scaffold(
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('new-chat'),
        heroTag: 'new-chat',
        onPressed: state.up ? () => _open(null) : null,
        icon: const Icon(Icons.add_comment_outlined),
        label: const Text('New chat'),
      ),
      body: RefreshIndicator(
        onRefresh: _load,
        child: ListView(
          padding: const EdgeInsets.only(bottom: 96),
          children: [
            ListTile(
              title: Text('${widget.picked.project.name} on ${widget.picked.machine.name}'),
              subtitle: Row(
                children: [
                  RoadDot(state),
                  const SizedBox(width: Space.s2),
                  Expanded(child: Text(roadText(state), style: t.bodySmall)),
                ],
              ),
            ),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.all(Space.edge),
                child: Text(_error!, key: const Key('chats-error'), style: t.bodySmall),
              ),
            if (chats == null && _error == null && state.up) const LinearProgressIndicator(),
            if (chats != null && chats.isEmpty)
              Padding(
                padding: const EdgeInsets.all(Space.s8),
                child: Text(
                  'No chats in this project yet. Start one with New chat.',
                  style: t.bodySmall,
                  textAlign: TextAlign.center,
                ),
              ),
            for (final c in chats ?? const <ChatSession>[])
              ListTile(
                key: Key('chat-${c.id}'),
                leading: Icon(
                  c.working ? Icons.pending_outlined : Icons.chat_bubble_outline,
                  color: c.status == 'waiting'
                      ? StatusColors.waiting
                      : c.working
                      ? StatusColors.running
                      : null,
                ),
                title: Text(c.title.isEmpty ? 'New chat' : c.title, maxLines: 1, overflow: TextOverflow.ellipsis),
                subtitle: Text(
                  '${statusName(c.status)} · ${modelName(c.model)} · ${agoText(c.updatedAt * 1000, now)}',
                  style: t.bodySmall,
                ),
                onTap: state.up ? () => _open(c) : null,
              ),
          ],
        ),
      ),
    );
  }
}

/// One chat, live; a new one when [session] is null (it starts with the first message).
class ChatScreen extends StatefulWidget {
  const ChatScreen({
    super.key,
    required this.picked,
    required this.links,
    required this.model,
    required this.mode,
    this.session,
    this.earlier = const {},
  });
  final Picked picked;
  final Links links;
  final ChatSession? session;

  /// Session id → the session it goes on from (a chat handed over is one chat, read up through its sessions).
  final Map<String, String> earlier;
  final String model;
  final String mode;

  @override
  State<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends State<ChatScreen> {
  late ChatSession? _session = widget.session;
  late String _model = widget.model;
  late String _mode = widget.mode;
  ChatReader _reader = ChatReader();
  StreamSubscription<Watched>? _watching;

  /// The lines shown, from line [_from] of the chat (stored ones, then the live ones that showed something).
  List<String> _lines = [];
  int _from = 0;

  /// PLAN-MULTI-RELAY 9: how many stored lines of the chat the screen has had (the line after the last one): a link
  /// that came back reads only what came after it. Every line but the live text as it is written is stored, so the
  /// count is the answer's lines plus each live line that is not that text.
  int _end = 0;
  bool _loadingOlder = false;

  /// Lines of the chat's earlier sessions (before a handover) shown above [_lines]; they start at line [_topFrom]
  /// of session [_topId] (null: none shown yet).
  List<String> _before = [];
  String? _topId;
  int _topFrom = 0;
  late final Map<String, String> _earlier = {...widget.earlier};

  /// Something above what is shown: an earlier part of the shown session, or an earlier session of the chat.
  bool get _hasAbove {
    final top = _topId;
    if (top == null) return _from > 0 || _earlier[_session?.id] != null;
    return _topFrom > 0 || _earlier[top] != null;
  }

  /// This screen's watch on the master, stopped by name when it closes.
  final _watchId = 'phone-${DateTime.now().microsecondsSinceEpoch}';
  final _text = TextEditingController();
  final _scroll = ScrollController();
  bool _wasUp = false;
  bool _sending = false;

  /// A message sent while reconnecting waits in the box for the link (PLAN-MULTI-RELAY 9).
  bool _queued = false;
  String? _error;

  /// An open question card's picks (`request-question` → labels) and typed words, until it is answered.
  final _picks = <String, Set<String>>{};
  final _own = <String, TextEditingController>{};

  TextEditingController _ownOf(String key) => _own[key] ??= TextEditingController();

  /// One question's answer as the window writes it: the picked options, then ". " and the owner's own words.
  String _answerOf(String rid, int i, AskedQuestion q) {
    final picked = [
      for (final (label, _) in q.options)
        if (_picks['$rid-$i']?.contains(label) ?? false) label,
    ].join(', ');
    final own = (_own['$rid-$i']?.text ?? '').trim();
    return picked.isEmpty ? own : (own.isEmpty ? picked : '$picked. $own');
  }

  /// Step 55: files going with the next message (picked, or images pasted from the keyboard).
  final List<Attachment> _files = [];

  /// The chat's handover as the master tells it (step 60): offered, under way (with the messages it holds for the
  /// new session), or a starred chat's kept note; null when none.
  Map<String, dynamic>? _handover;

  /// The handover shown for the open session, and only for it.
  Map<String, dynamic>? get _shownHandover {
    final h = _handover;
    return h != null && h['from'] == _session?.id ? h : null;
  }

  String get _id => widget.picked.machine.id;

  @override
  void initState() {
    super.initState();
    widget.links.addListener(_changed);
    _scroll.addListener(_nearTop);
    _changed();
  }

  @override
  void dispose() {
    widget.links.removeListener(_changed);
    _watching?.cancel();
    final s = _session;
    if (s != null && widget.links.stateOf(_id).up) {
      unawaited(
        widget.links.call(_id, 'agent_unwatch', {'sessionId': s.id, 'watchId': _watchId}).catchError((_) => null),
      );
    }
    // Step 56: leaving the chat stops its reading.
    unawaited(ReadAloud.instance.stop());
    _text.dispose();
    for (final o in _own.values) {
      o.dispose();
    }
    _scroll.dispose();
    super.dispose();
  }

  /// The link came up (again): the chat is followed again, read from where the screen's part starts.
  void _changed() {
    final up = widget.links.stateOf(_id).up;
    if (up && !_wasUp && _session != null) _watch();
    // PLAN-MULTI-RELAY 9: a message sent while reconnecting goes now, once.
    final queued = up && !_wasUp && _queued;
    _wasUp = up;
    if (queued) {
      _queued = false;
      unawaited(_send());
    }
    if (mounted) setState(() {});
  }

  void _watch() {
    _watching?.cancel();
    // Followed again (the link came back): only what came after the last line the screen has (PLAN-MULTI-RELAY 9).
    // A master from before parts answers the whole chat (no `from`), read from its start.
    final again = _lines.isNotEmpty;
    final end = _end;
    // A reader scrolled up to read stays where they are when the chat is followed again.
    final follow = !again || _atEnd();
    _watching = widget.links
        .watch(_id, 'agent_watch', {
          'sessionId': _session!.id,
          'watchId': _watchId,
          if (again) 'from': end else 'limit': chatPartLines,
        })
        .listen(
          (w) {
            final v = w.value;
            if (w.isAnswer) {
              final m = v is Map<String, dynamic> ? v : const <String, dynamic>{};
              final lines = [for (final l in (m['lines'] as List? ?? const [])) '$l'];
              final from = (m['from'] as num?)?.toInt();
              setState(() {
                if (again && from == end) {
                  // What came while the link was down goes on after what the screen has.
                  for (final l in lines) {
                    if (_reader.add(l)) _lines.add(l);
                  }
                } else {
                  _from = from ?? 0;
                  _lines = lines;
                  _reader = _read([..._before, ...lines]);
                }
                _end = (from ?? 0) + lines.length;
                if (m['session'] != null) _session = _known(ChatSession.fromJson(m['session']));
                _handover = m['handover'] is Map<String, dynamic> ? m['handover'] : null;
                _error = null;
              });
              // Step 58: the chat was handed over while this phone was away: it goes on in the newer session.
              final later = m['continuedBy'];
              if (later is Map<String, dynamic>) {
                _moveTo(_known(ChatSession.fromJson(later)));
                return;
              }
              if (follow) _toEnd();
              // A session just handed over has little of its own yet: the end of the one before shows above it.
              if (!again && _before.isEmpty && lines.length < 100 && _hasAbove) unawaited(_loadOlder());
              return;
            }
            if (v is! Map<String, dynamic>) return;
            switch (v['kind']) {
              case 'handover':
                final h = v['handover'];
                setState(() {
                  _handover = h is Map<String, dynamic> && h['stage'] != 'failed' ? h : null;
                  if (h is Map<String, dynamic> && h['stage'] == 'failed') {
                    _error = '${h['error'] ?? 'The handover did not go through; the chat stays as it was.'}';
                  }
                });
              case 'line':
                final line = '${v['line'] ?? ''}';
                // Only a reader at the end follows new lines; one scrolled up to read stays where they are.
                final follow = _atEnd();
                if (!line.contains('"stream_event"')) _end++;
                if (_reader.add(line)) {
                  if (!line.contains('"stream_event"')) _lines.add(line);
                  setState(() {});
                  if (follow) _toEnd();
                }
              case 'session':
                final now = _known(ChatSession.fromJson(v['session']));
                final was = _session;
                if (was != null && now.id != was.id) {
                  // The chat was handed over (on the window): it goes on here, in the new session.
                  if (now.continuesFrom == was.id) _moveTo(now);
                } else {
                  setState(() => _session = now);
                }
            }
          },
          onError: (Object e) {
            // PLAN-MULTI-RELAY 9: the link ended: it is tried again, and the line under the chat says so quietly.
            if (_linkGone(e)) return;
            if (mounted) setState(() => _error = '$e');
          },
        );
  }

  /// The core's words for a link that ended (master.rs GONE), or the link is not up now.
  bool _linkGone(Object e) => '$e'.contains('connection to the master has ended') || !widget.links.stateOf(_id).up;

  /// Notes where a session goes on from, for reading the chat up through its sessions.
  ChatSession _known(ChatSession s) {
    final from = s.continuesFrom;
    if (from != null) _earlier[s.id] = from;
    return s;
  }

  /// The chat went on in [next] after a handover: what is shown stays above, and [next] is followed from its start.
  void _moveTo(ChatSession next) {
    final old = _session!;
    _watching?.cancel();
    _watching = null;
    unawaited(
      widget.links.call(_id, 'agent_unwatch', {'sessionId': old.id, 'watchId': _watchId}).catchError((_) => null),
    );
    final follow = _atEnd();
    setState(() {
      if (_topId == null) {
        _topId = old.id;
        _topFrom = _from;
      }
      _before = [..._before, ..._lines];
      _lines = [];
      _from = 0;
      _end = 0;
      _session = next;
    });
    _watch();
    if (follow) _toEnd();
  }

  static ChatReader _read(List<String> lines) {
    final r = ChatReader();
    for (final l in lines) {
      r.add(l);
    }
    return r;
  }

  /// Scrolled up to the top: the part above is read.
  void _nearTop() {
    if (_scroll.hasClients && _scroll.position.pixels >= _scroll.position.maxScrollExtent - 40) {
      unawaited(_loadOlder());
    }
  }

  /// Reads the part of the chat above what is shown.
  Future<void> _loadOlder() async {
    final s = _session;
    if (s == null || !_hasAbove || _loadingOlder) return;
    // The part above: of the shown session, else of the session at the top, else the end of the one before it.
    final top = _topId;
    final (String id, int? before) = top == null
        ? (_from > 0 ? (s.id, _from) : (_earlier[s.id]!, null))
        : (_topFrom > 0 ? (top, _topFrom) : (_earlier[top]!, null));
    setState(() => _loadingOlder = true);
    try {
      final v = await widget.links.call(_id, 'agent_session_page', {
        'sessionId': id,
        'before': ?before,
        'limit': chatPartLines,
      });
      if (!mounted || v is! Map<String, dynamic>) return;
      final older = [for (final l in (v['lines'] as List? ?? const [])) '$l'];
      final from = (v['from'] as num?)?.toInt() ?? 0;
      final live = _reader.live;
      setState(() {
        if (id == s.id) {
          _from = from;
          _lines = [...older, ..._lines];
        } else {
          _topId = id;
          _topFrom = from;
          _before = [...older, ..._before];
        }
        _reader = _read([..._before, ..._lines])..live = live;
      });
    } catch (e) {
      if (mounted) setState(() => _error = '$e');
    } finally {
      if (mounted) setState(() => _loadingOlder = false);
    }
  }

  /// The view shows the newest part (the list is reversed: the end is the smallest offset).
  bool _atEnd() => !_scroll.hasClients || _scroll.position.pixels <= _scroll.position.minScrollExtent + 80;

  void _toEnd() => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (_scroll.hasClients) _scroll.jumpTo(_scroll.position.minScrollExtent);
  });

  Future<void> _send() async {
    final prompt = _text.text.trim();
    if (prompt.isEmpty || _sending) return;
    // PLAN-MULTI-RELAY 9: while reconnecting the message waits in the box and goes when the link is back.
    if (!widget.links.stateOf(_id).up) {
      setState(() => _queued = true);
      return;
    }
    setState(() {
      _sending = true;
      _error = null;
    });
    final s = _session;
    final h = _shownHandover;
    try {
      if (h != null && h['stage'] == 'noted') {
        // A starred chat's kept note and this message start the new session (in the master).
        await widget.links.call(_id, 'agent_handover_note', {
          'sessionId': s!.id,
          'note': '${h['note'] ?? ''}',
          'message': prompt,
          'via': 'phone',
        });
        if (mounted) _text.clear();
        return;
      }
      final started = await widget.links.call(_id, 'agent_start', {
        'projectId': widget.picked.project.id,
        'sessionId': ?s?.id,
        'prompt': prompt,
        'model': _model,
        'mode': _mode,
        'agent': s?.agent ?? 'claude-code',
        'indexTools': true,
        'browserTools': true,
        if (_files.isNotEmpty) 'files': [for (final f in _files) f.toJson()],
        'via': 'phone',
      });
      if (!mounted) return;
      _text.clear();
      setState(_files.clear);
      if (s == null) {
        setState(() => _session = ChatSession.fromJson(started));
        _watch();
      } else if (started is Map<String, dynamic> && started['id'] != s.id && _session?.id == s.id) {
        // Step 58: the master sent the message on to the chat's newer session (a handover this phone missed).
        _moveTo(_known(ChatSession.fromJson(started)));
      }
    } catch (e) {
      // The link ended while it went: it may have arrived, so it is not sent again by itself (never twice).
      final why = _linkGone(e)
          ? 'The connection dropped while sending. If your message is not in the chat once it is back, send it again.'
          : '$e';
      if (mounted) setState(() => _error = why);
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  /// Adds files to the next message; the ones that cannot go are said in plain words.
  void _take(Iterable<Attached> got) {
    final refused = [for (final a in got) ?a.refused];
    setState(() {
      _files.addAll([for (final a in got) ?a.attachment]);
      _error = refused.isEmpty ? null : refused.join('\n');
    });
  }

  Future<void> _attach() async {
    try {
      final picked = await pickFiles();
      final got = <Attached>[];
      for (final f in picked) {
        final early = f.size == null ? null : refusedBySize(f.name, f.size!);
        got.add(early != null ? (attachment: null, refused: early) : attachmentOf(f.name, await f.read()));
      }
      if (mounted && got.isNotEmpty) _take(got);
    } catch (e) {
      if (mounted) setState(() => _error = 'The files could not be read: $e');
    }
  }

  /// An image put in the message box from the keyboard (Gboard's clipboard or its image picker).
  void _inserted(KeyboardInsertedContent c) {
    final data = c.data;
    if (data == null) return;
    final name = pastedName(c.uri, c.mimeType, _files.where((f) => f.kind == 'image').length + 1);
    _take([attachmentOf(name, data, mediaType: c.mimeType)]);
  }

  Future<void> _do(String cmd, Map<String, Object?> args) async {
    try {
      await widget.links.call(_id, cmd, {'sessionId': _session!.id, ...args});
    } catch (e) {
      if (mounted) setState(() => _error = '$e');
    }
  }

  Future<void> _pick() async {
    // Kept outside the builder: the sheet's route rebuilds it (opening,
    // insets), which would put the choices back to the old ones.
    var model = _model;
    var mode = _mode;
    final picked = await showModalBottomSheet<(String, String)>(
      context: context,
      showDragHandle: true,
      isScrollControlled: true,
      builder: (sheet) {
        final t = Theme.of(sheet).textTheme;
        return StatefulBuilder(
          builder: (sheet, set) => SafeArea(
            child: SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(Space.edge, 0, Space.edge, Space.s4),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('Model', style: t.titleMedium),
                  const SizedBox(height: Space.s2),
                  Wrap(
                    spacing: Space.s2,
                    children: [
                      for (final (id, name) in [
                        ...chatModels,
                        if (!chatModels.any((m) => m.$1 == model)) (model, modelName(model)),
                      ])
                        ChoiceChip(
                          key: Key('model-$id'),
                          label: Text(name),
                          selected: id == model,
                          onSelected: (_) => set(() => model = id),
                        ),
                    ],
                  ),
                  const SizedBox(height: Space.s4),
                  Text('Permissions', style: t.titleMedium),
                  RadioGroup<String>(
                    groupValue: mode,
                    onChanged: (v) => set(() => mode = v ?? mode),
                    child: Column(
                      children: [
                        for (final (id, name, about) in chatModes)
                          RadioListTile<String>(
                            key: Key('mode-$id'),
                            contentPadding: EdgeInsets.zero,
                            value: id,
                            title: Text(name),
                            subtitle: Text(about, style: t.bodySmall),
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(height: Space.s2),
                  Align(
                    alignment: Alignment.centerRight,
                    child: FilledButton(
                      key: const Key('pick-done'),
                      onPressed: () => Navigator.of(sheet).pop((model, mode)),
                      child: const Text('Use these'),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
    if (picked != null && mounted) {
      setState(() {
        _model = picked.$1;
        _mode = picked.$2;
      });
    }
  }

  /// Images sent with messages, loaded once each from the master.
  final _sentImages = <String, Future<Object?>>{};

  Future<Object?> _sentImage(String file) =>
      _sentImages[file] ??= widget.links.call(_id, 'attachment_image', {'file': file});

  /// An image sent with a message: small in the bubble, full screen on a tap.
  Widget _attachedImage(String name, String file) {
    return InkWell(
      key: Key('sent-image-$file'),
      onTap: () => Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => PictureScreen(title: name, load: () => _sentImage(file)),
        ),
      ),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(Space.s2),
        child: FutureBuilder<Object?>(
          future: _sentImage(file),
          builder: (context, snap) {
            final bytes = pictureBytes(snap.data);
            if (bytes != null) {
              return Image.memory(bytes, width: 120, height: 120, fit: BoxFit.cover, semanticLabel: name);
            }
            return SizedBox(
              width: 120,
              height: 120,
              child: Center(
                child: snap.connectionState == ConnectionState.done
                    ? Tooltip(message: name, child: const Icon(Icons.broken_image_outlined))
                    : const SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2)),
              ),
            );
          },
        ),
      ),
    );
  }

  Widget _item(ChatItem item, ChatSession? s) {
    final t = Theme.of(context).textTheme;
    final c = Theme.of(context).colorScheme;
    switch (item) {
      case Said(:final text, :final during, :final images, :final files):
        return Align(
          alignment: Alignment.centerRight,
          child: Container(
            margin: const EdgeInsets.only(left: Space.s8, top: Space.s2, bottom: Space.s2),
            padding: const EdgeInsets.all(Space.s3),
            decoration: BoxDecoration(color: c.primaryContainer, borderRadius: BorderRadius.circular(Space.cardRadius)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                if (images.isNotEmpty || files.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(bottom: Space.s2),
                    child: Wrap(
                      alignment: WrapAlignment.end,
                      spacing: Space.s2,
                      runSpacing: Space.s2,
                      children: [
                        for (final (name, file) in images) _attachedImage(name, file),
                        for (final name in files)
                          Chip(
                            key: Key('sent-file-$name'),
                            avatar: const Icon(Icons.description_outlined, size: 16),
                            label: Text(name),
                            visualDensity: VisualDensity.compact,
                          ),
                      ],
                    ),
                  ),
                if (text.trim().isNotEmpty)
                  SelectableText(text, style: t.bodyMedium?.copyWith(color: c.onPrimaryContainer)),
                if (during) Text('Added while it worked', style: t.labelSmall),
              ],
            ),
          ),
        );
      case Answer(:final text):
        return Padding(
          padding: const EdgeInsets.symmetric(vertical: Space.s2),
          child: MarkdownText(text, style: t.bodyMedium),
        );
      case ToolUse(:final name, :final detail, :final failed):
        return Padding(
          padding: const EdgeInsets.symmetric(vertical: Space.s1),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(
                failed ? Icons.error_outline : Icons.build_outlined,
                size: 16,
                color: failed ? StatusColors.failed : c.outline,
              ),
              const SizedBox(width: Space.s2),
              Expanded(
                child: Text(
                  detail.isEmpty ? name : '$name · $detail',
                  style: t.bodySmall?.copyWith(fontFamily: 'monospace'),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
        );
      case Ask(:final requestId, :final tool, :final detail, :final allowed, :final job, :final byJob):
        final open = s != null && _reader.open(item, s);
        return Card(
          key: Key('ask-$requestId'),
          margin: const EdgeInsets.symmetric(vertical: Space.s2),
          child: Padding(
            padding: const EdgeInsets.all(Space.s3),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('The agent asks to use $tool', style: t.titleSmall),
                if (detail.isNotEmpty) ...[
                  const SizedBox(height: Space.s1),
                  Text(detail, style: t.bodySmall?.copyWith(fontFamily: 'monospace')),
                ],
                const SizedBox(height: Space.s2),
                if (open)
                  Wrap(
                    alignment: WrapAlignment.end,
                    spacing: Space.s2,
                    runSpacing: Space.s2,
                    children: [
                      OutlinedButton(
                        key: Key('deny-$requestId'),
                        onPressed: () => _do('agent_respond', {'requestId': requestId, 'allow': false, 'remember': ''}),
                        child: const Text('Deny'),
                      ),
                      // A screen act: routine acts go ahead until this job ends; delete, send, post and access
                      // still ask every time.
                      if (job)
                        OutlinedButton(
                          key: Key('allow-job-$requestId'),
                          onPressed: () async {
                            if (!await confirmRisky(context, 'Allow the agent to use $tool for this job')) return;
                            await _do('agent_respond', {'requestId': requestId, 'allow': true, 'remember': 'job'});
                          },
                          child: const Text('Allow for this job'),
                        ),
                      FilledButton(
                        key: Key('allow-$requestId'),
                        onPressed: () async {
                          // Allowing a tool can run a command, write, delete or push: the lock asks first when
                          // the owner turned that on.
                          if (!await confirmRisky(context, 'Allow the agent to use $tool')) return;
                          await _do('agent_respond', {'requestId': requestId, 'allow': true, 'remember': ''});
                        },
                        child: const Text('Allow'),
                      ),
                    ],
                  )
                else
                  Text(switch (allowed) {
                    true => byJob ? 'Allowed for this job' : 'Allowed',
                    false => 'Denied',
                    null => 'Answered elsewhere',
                  }, style: t.labelMedium),
              ],
            ),
          ),
        );
      case Picture(:final name, :final file):
        return Padding(
          padding: const EdgeInsets.symmetric(vertical: Space.s1),
          child: Align(alignment: Alignment.centerLeft, child: _attachedImage(name, file)),
        );
      case Question():
        return _questionCard(item, s, t, c);
      case Note(:final text, :final bad):
        return Padding(
          padding: const EdgeInsets.symmetric(vertical: Space.s2),
          child: Text(text, style: t.bodySmall?.copyWith(color: bad ? StatusColors.failed : c.outline)),
        );
    }
  }

  /// The agent's questions: each with its options to tap and room for the owner's own words; answered all at once.
  Widget _questionCard(Question q, ChatSession? s, TextTheme t, ColorScheme c) {
    final rid = q.requestId;
    final open = s != null && _reader.openQuestion(q, s);
    final n = q.questions.length;
    final ready = [for (var i = 0; i < n; i++) _answerOf(rid, i, q.questions[i])].any((a) => a.isNotEmpty);
    return Card(
      key: Key('question-$rid'),
      margin: const EdgeInsets.symmetric(vertical: Space.s2),
      child: Padding(
        padding: const EdgeInsets.all(Space.s3),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(n == 1 ? 'A question for you' : '$n questions for you', style: t.titleSmall),
            for (var i = 0; i < n; i++) ...[
              const SizedBox(height: Space.s3),
              if (q.questions[i].header.isNotEmpty) Text(q.questions[i].header, style: t.labelMedium),
              Text(q.questions[i].question, style: t.bodyMedium),
              const SizedBox(height: Space.s1),
              if (open) ...[
                Wrap(
                  spacing: Space.s2,
                  runSpacing: Space.s1,
                  children: [
                    for (final (label, meaning) in q.questions[i].options)
                      Tooltip(
                        message: meaning,
                        child: FilterChip(
                          key: Key('$rid-$i-$label'),
                          label: Text(label),
                          selected: _picks['$rid-$i']?.contains(label) ?? false,
                          onSelected: (on) => setState(() {
                            final picked = _picks.putIfAbsent('$rid-$i', () => <String>{});
                            if (!q.questions[i].multi) picked.clear();
                            if (on) picked.add(label);
                          }),
                        ),
                      ),
                  ],
                ),
                TextField(
                  key: Key('$rid-$i-own'),
                  controller: _ownOf('$rid-$i'),
                  minLines: 1,
                  maxLines: 6,
                  onChanged: (_) => setState(() {}),
                  decoration: const InputDecoration(hintText: 'Your own answer, or more about your pick'),
                ),
              ] else if ((q.answers[q.questions[i].question] ?? '').isNotEmpty)
                Text(q.answers[q.questions[i].question]!, style: t.bodyMedium?.copyWith(color: c.primary)),
            ],
            const SizedBox(height: Space.s2),
            if (open)
              Wrap(
                alignment: WrapAlignment.end,
                spacing: Space.s2,
                children: [
                  OutlinedButton(
                    key: Key('not-now-$rid'),
                    onPressed: () => _do('agent_respond', {'requestId': rid, 'allow': false, 'remember': ''}),
                    child: const Text('Not now'),
                  ),
                  FilledButton(
                    key: Key('answer-$rid'),
                    onPressed: ready
                        ? () => _do('agent_respond', {
                            'requestId': rid,
                            'answers': {
                              for (var i = 0; i < n; i++)
                                if (_answerOf(rid, i, q.questions[i]).isNotEmpty)
                                  q.questions[i].question: _answerOf(rid, i, q.questions[i]),
                            },
                          })
                        : null,
                    child: const Text('Answer'),
                  ),
                ],
              )
            else
              Text(switch (q.done) {
                true => 'Answered',
                false => 'Not answered',
                null => 'Answered elsewhere',
              }, style: t.labelMedium),
          ],
        ),
      ),
    );
  }

  /// The handover line: an offer (hand over now or not now), one under way, or a kept note the next message uses.
  Widget _handoverBar(Map<String, dynamic> h, TextTheme t, bool up) {
    final held = (h['held'] as List?)?.length ?? 0;
    final Widget body = switch (h['stage']) {
      'offer' => Row(
        children: [
          Expanded(child: Text('This chat is long. Hand it over to a new session?', style: t.bodySmall)),
          TextButton(
            key: const Key('chat-handover-not-now'),
            onPressed: up ? () => _handoverCall('agent_handover_not_now', {}) : null,
            child: const Text('Not now'),
          ),
          TextButton(
            key: const Key('chat-handover-now'),
            onPressed: up ? () => _handoverCall('agent_handover', {'noteOnly': false}) : null,
            child: const Text('Hand over now'),
          ),
        ],
      ),
      'noted' => Text(
        'A handover note is kept for this chat: your next message starts a new session from it.',
        style: t.bodySmall,
      ),
      _ => Text(
        held == 0
            ? 'Handing over to a new session…'
            : 'Handing over to a new session · $held ${held == 1 ? 'message waits' : 'messages wait'} for it',
        style: t.bodySmall,
      ),
    };
    return Padding(
      key: const Key('chat-handover'),
      padding: const EdgeInsets.symmetric(horizontal: Space.edge),
      child: body,
    );
  }

  Future<void> _handoverCall(String cmd, Map<String, Object?> args) async {
    if (cmd == 'agent_handover_not_now') setState(() => _handover = null);
    await _do(cmd, args);
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final s = _session;
    final link = widget.links.stateOf(_id);
    final up = link.up;
    final items = _reader.items;
    return Scaffold(
      appBar: AppBar(
        title: Text(
          s == null ? 'New chat' : (s.title.isEmpty ? 'Chat' : s.title),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        actions: [
          if (s != null && s.working)
            IconButton(
              key: const Key('chat-stop'),
              tooltip: 'Stop this turn',
              icon: const Icon(Icons.stop_circle_outlined),
              onPressed: up ? () => _do('agent_interrupt', {}) : null,
            ),
        ],
      ),
      body: SafeArea(
        child: Column(
          children: [
            if (s != null)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: Space.edge),
                child: Row(
                  children: [
                    Text(statusName(s.status), key: const Key('chat-status'), style: t.labelMedium),
                    const Spacer(),
                    Text(costText(s.costUsd), style: t.labelSmall),
                  ],
                ),
              ),
            if (s != null && s.working) const LinearProgressIndicator(minHeight: 2),
            Expanded(
              child: Stack(
                children: [
                  Positioned.fill(
                    child: ChatTextScaled(
                      size: ChatTextSize.instance,
                      child: items.isEmpty && _reader.live.isEmpty
                          ? Center(
                              child: Padding(
                                padding: const EdgeInsets.all(Space.s8),
                                child: Text(
                                  s == null
                                      ? 'Ask the agent on ${widget.picked.machine.name} about ${widget.picked.project.name}.'
                                      : '',
                                  style: t.bodySmall,
                                  textAlign: TextAlign.center,
                                ),
                              ),
                            )
                          // Read from the bottom (the newest is first): a part read above leaves the view where it is.
                          : ListView(
                              key: const Key('chat-items'),
                              controller: _scroll,
                              reverse: true,
                              padding: const EdgeInsets.symmetric(horizontal: Space.edge, vertical: Space.s2),
                              children: [
                                if (_reader.live.isNotEmpty)
                                  Padding(
                                    padding: const EdgeInsets.symmetric(vertical: Space.s2),
                                    child: Text(_reader.live, key: const Key('chat-live'), style: t.bodyMedium),
                                  ),
                                for (final i in items.reversed) _item(i, s),
                                if (_hasAbove)
                                  Center(
                                    key: const Key('chat-top'),
                                    child: _loadingOlder
                                        ? const Padding(
                                            padding: EdgeInsets.all(Space.s2),
                                            child: SizedBox(
                                              width: 18,
                                              height: 18,
                                              child: CircularProgressIndicator(strokeWidth: 2),
                                            ),
                                          )
                                        : TextButton(
                                            key: const Key('chat-earlier'),
                                            onPressed: up ? _loadOlder : null,
                                            child: const Text('Show earlier'),
                                          ),
                                  ),
                              ],
                            ),
                    ),
                  ),
                  // Step 54: the chat's own text size, kept by this phone; step 56: its speaker beside it.
                  Positioned(
                    top: Space.s1,
                    right: Space.s2,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        ReadAloudButton(read: ReadAloud.instance, answer: lastAnswer(items)),
                        const SizedBox(width: 2),
                        ChatTextSizeButtons(size: ChatTextSize.instance),
                      ],
                    ),
                  ),
                ],
              ),
            ),
            if (_shownHandover case final h?) _handoverBar(h, t, up),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: Space.edge),
                child: Text(
                  _error!,
                  key: const Key('chat-error'),
                  style: t.bodySmall?.copyWith(color: StatusColors.failed),
                ),
              ),
            if (!up)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: Space.edge),
                child: Text(
                  _queued ? 'Reconnecting… your message goes when the connection is back.' : roadText(link),
                  key: const Key('chat-road'),
                  // Red only once it has failed for over a minute; before that it is being tried again quietly.
                  style: link.road == Road.offline && !link.reconnecting
                      ? t.bodySmall?.copyWith(color: StatusColors.failed)
                      : t.bodySmall,
                ),
              ),
            Padding(
              padding: const EdgeInsets.fromLTRB(Space.s2, Space.s1, Space.s2, Space.s2),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  TextButton.icon(
                    key: const Key('chat-pick'),
                    onPressed: _pick,
                    icon: const Icon(Icons.tune, size: 16),
                    label: Text('${modelName(_model)} · ${modeName(_mode)}'),
                  ),
                  if (_files.isNotEmpty)
                    Wrap(
                      spacing: Space.s1,
                      children: [
                        for (final (i, f) in _files.indexed)
                          InputChip(
                            key: Key('chat-file-$i'),
                            avatar: Icon(
                              f.kind == 'image' ? Icons.image_outlined : Icons.description_outlined,
                              size: 16,
                            ),
                            label: Text(f.name, overflow: TextOverflow.ellipsis),
                            onDeleted: () => setState(() => _files.removeAt(i)),
                            deleteButtonTooltipMessage: 'Remove',
                          ),
                      ],
                    ),
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.end,
                    children: [
                      IconButton(
                        key: const Key('chat-attach'),
                        tooltip: 'Attach images or text files',
                        onPressed: _sending ? null : _attach,
                        icon: const Icon(Icons.attach_file),
                      ),
                      Expanded(
                        child: TextField(
                          key: const Key('chat-input'),
                          controller: _text,
                          contentInsertionConfiguration: ContentInsertionConfiguration(
                            onContentInserted: _inserted,
                            allowedMimeTypes: const ['image/png', 'image/jpeg', 'image/gif', 'image/webp'],
                          ),
                          minLines: 1,
                          maxLines: 6,
                          textCapitalization: TextCapitalization.sentences,
                          decoration: InputDecoration(
                            hintText: s != null && s.working ? 'Add to the task…' : 'Message the agent…',
                          ),
                        ),
                      ),
                      const SizedBox(width: Space.s2),
                      IconButton.filled(
                        key: const Key('chat-send'),
                        tooltip: 'Send',
                        onPressed: (up || link.reconnecting) && !_sending && !_queued ? _send : null,
                        icon: _sending
                            ? const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2))
                            : const Icon(Icons.send),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
