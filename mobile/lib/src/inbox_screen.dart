// The Inbox tab and an item's page (PLAN-MOBILE step 8): questions waiting for the owner first, then the plans' review
// lists, then the rest; a question is answered in words or with one of its quick answers, the same way a window has.

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'inbox.dart';

/// "just now", "5 min ago", "3 h ago", "2 d ago".
String agoText(int atMs, DateTime now) {
  final d = now.difference(DateTime.fromMillisecondsSinceEpoch(atMs));
  if (d.inMinutes < 1) return 'just now';
  if (d.inHours < 1) return '${d.inMinutes} min ago';
  if (d.inDays < 1) return '${d.inHours} h ago';
  return '${d.inDays} d ago';
}

IconData _icon(InboxItem i) => switch (i.type) {
  'answer' when i.kind == 'reminder' => Icons.alarm,
  'answer' => Icons.help_outline,
  'problem' => Icons.error_outline,
  _ => Icons.info_outline,
};

class InboxScreen extends StatelessWidget {
  const InboxScreen({super.key, required this.inbox, required this.empty, this.now});
  final Inbox inbox;
  final Widget empty;

  /// The clock (tests give their own).
  final DateTime Function()? now;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: inbox,
      builder: (context, _) {
        final all = inbox.items;
        if (all.isEmpty) return empty;
        final t = Theme.of(context).textTheme;
        final questions = all.where((i) => i.isOpenQuestion).toList();
        final reviews = all.where((i) => i.isOpenReview).toList();
        final rest = all.where((i) => !i.isOpenQuestion && !i.isOpenReview).toList();
        Widget head(String s) => Padding(
          padding: const EdgeInsets.fromLTRB(Space.edge, Space.s4, Space.edge, Space.s1),
          child: Text(s, style: t.titleSmall),
        );
        return ListView(
          key: const Key('inbox-list'),
          children: [
            if (questions.isNotEmpty) ...[head('Needs your answer'), for (final i in questions) _tile(context, i)],
            if (reviews.isNotEmpty) ...[head('To look at'), for (final i in reviews) _tile(context, i)],
            if (rest.isNotEmpty) ...[
              if (questions.isNotEmpty || reviews.isNotEmpty) head('Earlier'),
              for (final i in rest) _tile(context, i),
            ],
          ],
        );
      },
    );
  }

  Widget _tile(BuildContext context, InboxItem i) {
    final t = Theme.of(context).textTheme;
    final m = inbox.machineOf(i);
    final machine = m == null || m.name.isEmpty ? 'Unnamed computer' : m.name;
    final when = agoText(i.at, (now ?? DateTime.now)());
    final bold = !i.read || i.isOpenQuestion;
    return ListTile(
      key: Key('inbox-${i.id}'),
      leading: Icon(_icon(i)),
      title: Text(
        i.title,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
        style: bold ? const TextStyle(fontWeight: FontWeight.w600) : null,
      ),
      subtitle: Text(
        [machine, when, if (inbox.offline(i)) 'offline', if (i.status == 'answered') 'answered'].join(' · '),
        style: t.bodySmall,
      ),
      onTap: () => Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => InboxItemScreen(inbox: inbox, item: i),
        ),
      ),
    );
  }
}

class InboxItemScreen extends StatefulWidget {
  const InboxItemScreen({super.key, required this.inbox, required this.item});
  final Inbox inbox;
  final InboxItem item;

  @override
  State<InboxItemScreen> createState() => _InboxItemScreenState();
}

/// The item as the Inbox has it now (it may have been answered elsewhere meanwhile); followed by its key too, as an
/// older computer gives a changed item a new id.
InboxItem currentItem(Inbox inbox, InboxItem w) {
  final all = inbox.items.where((i) => i.machineId == w.machineId);
  return all.where((i) => i.id == w.id).firstOrNull ??
      (w.key == null ? null : all.where((i) => i.key == w.key).firstOrNull) ??
      w;
}

class _InboxItemScreenState extends State<InboxItemScreen> {
  @override
  void initState() {
    super.initState();
    widget.inbox.markRead(widget.item).ignore();
  }

  Future<void> _remove() async {
    try {
      await widget.inbox.remove(currentItem(widget.inbox, widget.item));
      if (mounted) Navigator.of(context).pop();
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.inbox,
      builder: (context, _) {
        final i = currentItem(widget.inbox, widget.item);
        final offline = widget.inbox.offline(i);
        final m = widget.inbox.machineOf(i);
        return Scaffold(
          appBar: AppBar(
            title: Text(m == null || m.name.isEmpty ? 'Inbox' : m.name),
            actions: [
              if (!i.isOpenQuestion && !offline)
                IconButton(
                  key: const Key('inbox-remove'),
                  tooltip: 'Remove',
                  icon: const Icon(Icons.delete_outline),
                  onPressed: _remove,
                ),
            ],
          ),
          body: InboxItemBody(
            inbox: widget.inbox,
            item: widget.item,
            onSettled: (text) {
              ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
              Navigator.of(context).pop();
            },
          ),
        );
      },
    );
  }
}

/// An item's text and its answer form: on its own page, or in a run screen's question bubble. `words` keeps the typed
/// words outside it (a bubble collapsed keeps them); `onSettled` is told when the answer settled it.
class InboxItemBody extends StatefulWidget {
  const InboxItemBody({super.key, required this.inbox, required this.item, required this.onSettled, this.words});
  final Inbox inbox;
  final InboxItem item;
  final void Function(String text) onSettled;
  final TextEditingController? words;

  @override
  State<InboxItemBody> createState() => _InboxItemBodyState();
}

class _InboxItemBodyState extends State<InboxItemBody> {
  TextEditingController? _own;
  TextEditingController get _text => widget.words ?? (_own ??= TextEditingController());
  bool _busy = false;
  bool _late = false;

  /// What the computer said to the last answer on a run card (a card to confirm, a plainer question).
  String? _said;

  InboxItem get _item => currentItem(widget.inbox, widget.item);

  @override
  void initState() {
    super.initState();
    _text.addListener(_typed);
  }

  @override
  void didUpdateWidget(InboxItemBody old) {
    super.didUpdateWidget(old);
    if (old.words != widget.words) {
      (old.words ?? _own)?.removeListener(_typed);
      _text.addListener(_typed);
    }
    if (old.item.key != widget.item.key || old.item.id != widget.item.id) {
      _said = null;
      _late = false;
    }
  }

  void _typed() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _text.removeListener(_typed);
    _own?.dispose();
    super.dispose();
  }

  Future<void> _send(String choice) async {
    setState(() => _busy = true);
    try {
      final secret = _item.form?.secret == true;
      final ok = await widget.inbox.answer(_item, InboxAnswer(choice, secret ? '' : _text.text));
      if (!mounted) return;
      if (ok) {
        _text.clear();
        widget.onSettled('Answer sent.');
      } else {
        setState(() => _late = true);
      }
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.inbox,
      builder: (context, _) {
        final i = _item;
        final t = Theme.of(context).textTheme;
        final offline = widget.inbox.offline(i);
        return ListView(
          padding: const EdgeInsets.all(Space.edge),
          children: [
            Text(i.title, style: t.titleMedium),
            const SizedBox(height: Space.s3),
            if (i.form?.card != null)
              ..._card(context, i.form!.card!)
            else if (i.text.isNotEmpty)
              SelectableText(i.text),
            const SizedBox(height: Space.s4),
            if (i.status == 'answered')
              Text(
                [
                  switch (i.answeredBy) {
                    null => 'Answered',
                    'phone' => 'Answered on a phone',
                    _ => 'Answered on a computer',
                  },
                  if (i.answerText != null && i.answerText!.isNotEmpty) ': ${i.answerText}',
                ].join(),
                key: const Key('inbox-answered'),
                style: t.bodyMedium,
              )
            else if (i.status == 'closed')
              Text('No longer asked.', style: t.bodyMedium)
            else if (i.type == 'answer' && offline)
              Text(
                'This computer cannot be reached now. Answer when it is back.',
                key: const Key('inbox-offline'),
                style: t.bodyMedium,
              )
            else if (i.type == 'answer')
              ..._form(context, i),
            if (_late) ...[
              const SizedBox(height: Space.s3),
              Text('Already answered somewhere else.', key: const Key('inbox-late'), style: t.bodyMedium),
            ],
          ],
        );
      },
    );
  }

  List<Widget> _card(BuildContext context, HoldCard c) {
    final t = Theme.of(context).textTheme;
    Widget part(String title, String? text) => text == null
        ? const SizedBox.shrink()
        : Padding(
            padding: const EdgeInsets.only(bottom: Space.s3),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(title, style: t.labelLarge),
                SelectableText(text, style: t.bodyMedium),
              ],
            ),
          );
    return [
      if (c.reply != null)
        Padding(
          padding: const EdgeInsets.only(bottom: Space.s3),
          child: Text(c.reply!),
        ),
      if (c.headline.isNotEmpty)
        Padding(
          padding: const EdgeInsets.only(bottom: Space.s3),
          child: Text(c.headline, style: t.titleSmall),
        ),
      part('What happened', c.happened),
      part('Why only you can do it', c.whyYou),
      part('What is wanted', c.wanted),
      if (c.snippet != null)
        Padding(
          padding: const EdgeInsets.only(bottom: Space.s3),
          child: Row(
            children: [
              Expanded(
                child: SelectableText(c.snippet!, style: const TextStyle(fontFamily: 'monospace')),
              ),
              IconButton(
                tooltip: 'Copy',
                icon: const Icon(Icons.copy, size: 18),
                onPressed: () => Clipboard.setData(ClipboardData(text: c.snippet!)),
              ),
            ],
          ),
        ),
      part('What Jagnar can do', c.canDo),
    ];
  }

  List<Widget> _form(BuildContext context, InboxItem i) {
    final f = i.form;
    final choices = f?.choices ?? const <Choice>[];
    if (f != null && f.runCard && !f.secret) return _runCard(context, i, f);
    if (f?.secret == true) {
      return [
        const Text(
          'This asks for a login or password. Type it on the computer, in the run panel of the plan, so it is kept '
          'as a private detail and never shown here.',
          key: Key('inbox-secret'),
        ),
      ];
    }
    final typed = _text.text.trim().isNotEmpty;
    final shown = typed && choices.isNotEmpty ? choices.skip(1) : choices;
    return [
      if (f?.placeholder != null)
        TextField(
          key: const Key('inbox-text'),
          controller: _text,
          enabled: !_busy,
          minLines: 2,
          maxLines: 6,
          decoration: InputDecoration(hintText: f!.placeholder, border: const OutlineInputBorder()),
        ),
      const SizedBox(height: Space.s3),
      Wrap(
        spacing: Space.s2,
        runSpacing: Space.s2,
        children: [
          if (typed && choices.isNotEmpty)
            FilledButton(
              key: const Key('inbox-send'),
              onPressed: _busy ? null : () => _send(choices.first.id),
              child: Text(i.kind == 'reminder' ? 'Remind me then' : 'Send answer'),
            ),
          for (final (n, c) in shown.indexed)
            n == 0 && !typed
                ? FilledButton(
                    key: Key('choice-${c.id}'),
                    onPressed: _busy ? null : () => _send(c.id),
                    child: Text(c.label),
                  )
                : OutlinedButton(
                    key: Key('choice-${c.id}'),
                    onPressed: _busy ? null : () => _send(c.id),
                    child: Text(c.label),
                  ),
        ],
      ),
    ];
  }

  /// A runner v2 blocker or plan change card (PLAN-RUNNER-V2 29b): the confirm it waits for and the answers it offers,
  /// answered through the computer's `plan_run_v2_answer` so the answer acts on the run there. Typed words are read
  /// there by their meaning; a blocker's words and "Do it here" go to its chat (`plan_run_v2_chat`, 29c).
  List<Widget> _runCard(BuildContext context, InboxItem i, AnswerForm f) {
    final t = Theme.of(context).textTheme;
    final change = f.changeId != null;
    final typed = _text.text.trim().isNotEmpty;
    return [
      if (f.toConfirm != null)
        Padding(
          key: const Key('inbox-run-confirm'),
          padding: const EdgeInsets.only(bottom: Space.s3),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('Waiting for your confirm', style: t.labelLarge),
              SelectableText(f.toConfirm!, style: t.bodyMedium),
            ],
          ),
        ),
      // What the computer said to the last answer, where it is seen at once (the sheet is short).
      if (_said != null && _said != f.toConfirm) ...[
        SelectableText(_said!, key: const Key('inbox-run-said'), style: t.bodyMedium),
        const SizedBox(height: Space.s3),
      ],
      TextField(
        key: const Key('inbox-run-words'),
        controller: _text,
        enabled: !_busy,
        minLines: 1,
        maxLines: 4,
        decoration: InputDecoration(
          hintText: change ? 'Or say what to change in it' : 'Or say it in your own words',
          border: const OutlineInputBorder(),
        ),
      ),
      const SizedBox(height: Space.s3),
      Wrap(
        spacing: Space.s2,
        runSpacing: Space.s2,
        children: [
          if (typed)
            FilledButton(
              key: const Key('inbox-run-send'),
              onPressed: _busy ? null : () => change ? _v2(i, 'say', words: _text.text) : _chat(i, words: _text.text),
              child: const Text('Send'),
            ),
          if (f.toConfirm != null || change)
            (typed ? OutlinedButton.new : FilledButton.new)(
              key: const Key('inbox-run-yes'),
              onPressed: _busy ? null : () => _v2(i, 'confirm'),
              child: const Text('Confirm'),
            ),
          if (change)
            OutlinedButton(
              key: const Key('inbox-run-leave'),
              onPressed: _busy ? null : () => _v2(i, 'leave'),
              child: const Text('Leave the plan as it is'),
            )
          else
            for (final (n, a) in f.offered.indexed)
              OutlinedButton(
                key: Key('inbox-run-offered-$n'),
                onPressed: _busy ? null : () => _v2(i, 'choose', index: n, words: _text.text),
                child: Text(a),
              ),
          if (!change)
            OutlinedButton(
              key: const Key('inbox-run-here'),
              onPressed: _busy ? null : () => _chat(i, words: _text.text, doHere: true),
              child: const Text('Do it here'),
            ),
        ],
      ),
    ];
  }

  /// The blocker's chat: the owner's words, or the step done here on the computer.
  Future<void> _chat(InboxItem i, {String words = '', bool doHere = false}) async {
    setState(() => _busy = true);
    try {
      final r = await widget.inbox.chatV2(i, words: words, doHere: doHere);
      if (!mounted) return;
      if (r.settled) {
        _text.clear();
        widget.onSettled(r.text);
        return;
      }
      setState(() {
        _said = r.text;
        _text.clear();
      });
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// One answer on a run card; a settled card closes this screen.
  Future<void> _v2(InboxItem i, String act, {int? index, String words = ''}) async {
    setState(() => _busy = true);
    try {
      var r = await widget.inbox.answerV2(i, act, index: index, words: words);
      // The screen was granted: the step's chat does it there, on the computer's screen, by itself.
      if (r.kind == 'do_here') {
        final c = await widget.inbox.chatV2(i, doHere: true, screen: true);
        r = V2Reply(r.kind, '${r.text}\n${c.text}');
      }
      if (!mounted) return;
      if (r.settled) {
        _text.clear();
        widget.onSettled(r.text);
        return;
      }
      setState(() {
        _said = r.text;
        if (act == 'reply' || act == 'say') _text.clear();
      });
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }
}
