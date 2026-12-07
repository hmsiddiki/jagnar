// The Inbox on the phone (PLAN-MOBILE step 8): every paired computer's Inbox in one list, followed live with
// `inbox_watch` while its link is up. A question is answered with the same `inbox_answer` a window sends (by "phone"):
// the first answer anywhere closes it everywhere, and the computer's run takes it from its Inbox, so nothing is asked
// again there. A computer whose link is down keeps its items listed, marked offline, and nothing is answered from that
// copy.

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'links.dart';
import 'rust/api/machines.dart' show PairedMachine;

/// One quick answer of a question's form.
class Choice {
  const Choice(this.id, this.label, [this.hint]);
  final String id;
  final String label;
  final String? hint;
}

/// A blocked or unfinished plan step's question laid out (the master writes it).
class HoldCard {
  const HoldCard({
    required this.headline,
    this.reply,
    this.happened,
    this.whyYou,
    this.wanted,
    this.snippet,
    this.canDo,
  });
  final String headline;
  final String? reply;
  final String? happened;
  final String? whyYou;
  final String? wanted;
  final String? snippet;
  final String? canDo;

  static HoldCard? fromJson(Object? j) {
    if (j is! Map<String, dynamic>) return null;
    String? t(String k) => (j[k] is String && (j[k] as String).trim().isNotEmpty) ? j[k] as String : null;
    final snip = j['snippet'];
    return HoldCard(
      headline: t('headline') ?? '',
      reply: t('reply'),
      happened: t('happened'),
      whyYou: t('whyYou'),
      wanted: t('wanted'),
      snippet: snip is Map<String, dynamic> ? snip['text'] as String? : null,
      canDo: t('canDo'),
    );
  }
}

/// A question's answer form.
class AnswerForm {
  const AnswerForm({
    this.choices = const [],
    this.placeholder,
    this.secret = false,
    this.card,
    this.runCard = false,
    this.offered = const [],
    this.toConfirm,
  });
  final List<Choice> choices;

  /// The text box's placeholder; null: no text box.
  final String? placeholder;

  /// It asks for a login or password: typed on the computer only.
  final bool secret;
  final HoldCard? card;

  /// Runner v2's blocker or plan change card (form type "blocker" or "plan_change"): the answers it offers, and the
  /// resolution card waiting for the owner's confirm. Its answer has its own effect on the computer (a grant, a brief
  /// line, a reopened step), so the phone shows it and never sends a plain Inbox answer for it.
  final bool runCard;
  final List<String> offered;
  final String? toConfirm;

  static AnswerForm? fromJson(Object? j) {
    if (j is! Map<String, dynamic>) return null;
    if (j['type'] == 'blocker' || j['type'] == 'plan_change') {
      final card = j['card'];
      return AnswerForm(
        runCard: true,
        secret: j['secret'] is String && (j['secret'] as String).isNotEmpty,
        offered: [for (final a in (j['answers'] as List? ?? const [])) '$a'],
        toConfirm: card is String && card.trim().isNotEmpty ? card.trim() : null,
      );
    }
    return AnswerForm(
      choices: [
        for (final c in (j['choices'] as List? ?? const []))
          if (c is Map<String, dynamic> && c['id'] is String)
            Choice(c['id'] as String, c['label'] as String? ?? c['id'] as String, c['hint'] as String?),
      ],
      placeholder: j['text'] as String?,
      secret: j['secret'] == true,
      card: HoldCard.fromJson(j['card']),
    );
  }
}

/// An item of a computer's Inbox.
class InboxItem {
  const InboxItem({
    required this.id,
    required this.machineId,
    required this.at,
    required this.type,
    required this.kind,
    required this.title,
    this.text = '',
    this.read = false,
    this.key,
    this.form,
    this.sourceKind,
    this.projectId,
    this.status = 'open',
    this.answerText,
    this.answeredBy,
  });

  final String id;
  final String machineId;

  /// Milliseconds since 1970.
  final int at;

  /// info, answer or problem.
  final String type;

  /// run, sign-in, knowledge, chats, drafts, reminder, task.
  final String kind;
  final String title;
  final String text;
  final bool read;
  final String? key;
  final AnswerForm? form;

  /// hold, changes-from or review.
  final String? sourceKind;
  final String? projectId;

  /// open, answered or closed.
  final String status;
  final String? answerText;
  final String? answeredBy;

  bool get isReview => sourceKind == 'review';

  /// A question still waiting for the owner (a reminder that came is one too).
  bool get isOpenQuestion => type == 'answer' && status == 'open' && !isReview;
  bool get isOpenReview => type == 'answer' && status == 'open' && isReview;

  static InboxItem fromJson(String machineId, Map<String, dynamic> j) {
    final source = j['source'];
    final answer = j['answer'];
    return InboxItem(
      id: j['id'] as String? ?? '',
      machineId: machineId,
      at: (j['at'] as num?)?.toInt() ?? 0,
      type: j['type'] as String? ?? 'info',
      kind: j['kind'] as String? ?? '',
      title: j['title'] as String? ?? '',
      text: j['text'] as String? ?? '',
      read: j['read'] == true,
      key: j['key'] as String?,
      form: AnswerForm.fromJson(j['form']),
      sourceKind: source is Map<String, dynamic> ? source['kind'] as String? : null,
      projectId: source is Map<String, dynamic> ? source['projectId'] as String? : null,
      status: j['status'] as String? ?? 'open',
      answerText: answer is Map<String, dynamic> ? answer['text'] as String? : null,
      answeredBy: j['answeredBy'] as String?,
    );
  }
}

/// The phone's answer to a question: a quick answer, with words (empty: none).
class InboxAnswer {
  const InboxAnswer(this.choice, [this.text = '']);
  final String choice;
  final String text;
}

class Inbox extends ChangeNotifier {
  Inbox(this.links) {
    links.addListener(_check);
  }

  final Links links;
  final _items = <String, List<InboxItem>>{};
  final _subs = <String, StreamSubscription<Watched>>{};
  final _following = <String>{};
  var _machines = <PairedMachine>[];
  bool _gone = false;

  /// Every computer's items, newest first.
  List<InboxItem> get items {
    final all = [for (final l in _items.values) ...l];
    all.sort((a, b) => b.at.compareTo(a.at));
    return all;
  }

  /// The questions waiting for the owner (the Inbox tab's badge).
  int get waiting => items.where((i) => i.isOpenQuestion).length;

  /// Its computer cannot be reached now: shown as it was, never answered from this copy.
  bool offline(InboxItem i) => !links.stateOf(i.machineId).up;

  PairedMachine? machineOf(InboxItem i) => _machines.where((m) => m.id == i.machineId).firstOrNull;

  /// Follows the paired computers' Inboxes; a forgotten computer's items go.
  void keep(List<PairedMachine> machines) {
    if (_gone) return;
    _machines = machines;
    final ids = {for (final m in machines) m.id};
    for (final id in {..._items.keys, ..._subs.keys}) {
      if (!ids.contains(id)) {
        _items.remove(id);
        _subs.remove(id)?.cancel();
        _following.remove(id);
      }
    }
    _check();
    notifyListeners();
  }

  /// A link came up: its Inbox is followed (again); one that went down stops being followed.
  void _check() {
    if (_gone) return;
    for (final m in _machines) {
      final up = links.stateOf(m.id).up;
      if (up && !_following.contains(m.id)) {
        _follow(m.id);
      } else if (!up && _following.remove(m.id)) {
        _subs.remove(m.id)?.cancel();
      }
    }
    notifyListeners();
  }

  void _follow(String id) {
    _following.add(id);
    _subs.remove(id)?.cancel();
    _subs[id] = links
        .watch(id, 'inbox_watch')
        .listen(
          (w) {
            if (w.isAnswer) {
              _set(id, w.value);
              return;
            }
            final e = w.value;
            final item = e is Map<String, dynamic> ? e['item'] : null;
            if (item is Map<String, dynamic>) {
              _put(InboxItem.fromJson(id, item));
            } else {
              unawaited(_reload(id));
            }
          },
          onError: (Object _) => _following.remove(id),
          onDone: () => _following.remove(id),
        );
  }

  void _set(String id, Object? list) {
    if (_gone) return;
    _items[id] = [
      for (final j in (list as List? ?? const []))
        if (j is Map<String, dynamic>) InboxItem.fromJson(id, j),
    ];
    notifyListeners();
  }

  /// A changed or new item; one with the same key replaces the older.
  void _put(InboxItem i) {
    if (_gone) return;
    final list = _items[i.machineId] ?? [];
    list.removeWhere((x) => x.id == i.id || (i.key != null && x.key == i.key));
    list.add(i);
    _items[i.machineId] = list;
    notifyListeners();
  }

  Future<void> _reload(String id) async {
    try {
      _set(id, await links.call(id, 'inbox_list'));
    } catch (_) {}
  }

  /// Answers a question: false when it was answered or closed elsewhere first.
  Future<bool> answer(InboxItem i, InboxAnswer a) async {
    final done = await links.call(i.machineId, 'inbox_answer', {
      'id': i.id,
      'answer': {'choice': a.choice, if (a.text.trim().isNotEmpty) 'text': a.text.trim()},
      'by': 'phone',
    });
    if (done is Map<String, dynamic>) {
      _put(InboxItem.fromJson(i.machineId, done));
      return true;
    }
    unawaited(_reload(i.machineId));
    return false;
  }

  /// Marks an item read (an open question stays unread: it still needs the owner).
  Future<void> markRead(InboxItem i) async {
    if (i.read || i.isOpenQuestion || offline(i)) return;
    await links.call(i.machineId, 'inbox_mark_read', {'id': i.id});
  }

  /// Removes an item; open questions are answered, not removed.
  Future<void> remove(InboxItem i) async {
    if (i.isOpenQuestion) return;
    await links.call(i.machineId, 'inbox_remove', {'id': i.id});
    _items[i.machineId]?.removeWhere((x) => x.id == i.id);
    notifyListeners();
  }

  @override
  void dispose() {
    _gone = true;
    links.removeListener(_check);
    for (final s in _subs.values) {
      s.cancel();
    }
    super.dispose();
  }
}
