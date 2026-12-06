import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:jagnar/src/markdown.dart';

/// Runs as plain text: each run, then its styles in a fixed order.
List<String> runs(String s) => [
  for (final (t, st) in mdRuns(s))
    [
      t,
      for (final m in MdStyle.values)
        if (st.contains(m)) m.name,
    ].join('|'),
];

void main() {
  group('mdBlocks', () {
    test('headings, paragraphs, lists, quotes, rules and fenced code', () {
      final b = mdBlocks('''
# Title
First line
second line.

- one
  more of one
- two
  - inner
1. first
2) second
> said
> again
---
```dart
var a = 1;

var b = 2;
```
after''');
      expect(b[0], isA<MdHeading>().having((h) => h.level, 'level', 1).having((h) => h.text, 'text', 'Title'));
      expect(b[1], isA<MdPara>().having((p) => p.text, 'text', 'First line second line.'));
      expect(b[2], isA<MdItem>().having((i) => i.text, 'text', 'one more of one').having((i) => i.mark, 'mark', '•'));
      expect(b[3], isA<MdItem>().having((i) => i.text, 'text', 'two'));
      expect(b[4], isA<MdItem>().having((i) => i.depth, 'depth', 1).having((i) => i.text, 'text', 'inner'));
      expect(b[5], isA<MdItem>().having((i) => i.mark, 'mark', '1.'));
      expect(b[6], isA<MdItem>().having((i) => i.mark, 'mark', '2.').having((i) => i.text, 'text', 'second'));
      expect(b[7], isA<MdQuote>().having((q) => q.text, 'text', 'said again'));
      expect(b[8], isA<MdRule>());
      expect(b[9], isA<MdCode>().having((c) => c.text, 'text', 'var a = 1;\n\nvar b = 2;'));
      expect(b[10], isA<MdPara>().having((p) => p.text, 'text', 'after'));
      expect(b, hasLength(11));
    });

    test('a fence never closed keeps the rest as code', () {
      final b = mdBlocks('look:\n```\nrm -rf build');
      expect(b.last, isA<MdCode>().having((c) => c.text, 'text', 'rm -rf build'));
    });
  });

  group('mdRuns', () {
    test('code, bold, italic and links', () {
      expect(runs('Files: `a.txt`, **bold `b`** and *it* or [the site](https://x.y).'), [
        'Files: ',
        'a.txt|code',
        ', ',
        'bold |bold',
        'b|code|bold',
        ' and ',
        'it|italic',
        ' or the site.',
      ]);
    });

    test('marks without a partner, snake_case and escapes stay as written', () {
      expect(runs(r'a * b, 2*3, my_var_name, \*not\*, `open'), [r'a * b, 2*3, my_var_name, *not*, `open']);
    });

    test('double backticks hold a backtick', () {
      expect(runs('``a ` b``'), ['a ` b|code']);
    });
  });

  testWidgets('an answer is drawn without its marks', (tester) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(body: MarkdownText('## Done\n\nI created `four.txt` with **four**.\n\n- one\n- two')),
      ),
    );
    expect(find.text('Done', findRichText: true), findsOneWidget);
    expect(find.text('I created four.txt with four.', findRichText: true), findsOneWidget);
    expect(find.text('•'), findsNWidgets(2));
    expect(find.textContaining('`'), findsNothing);
    expect(find.textContaining('**'), findsNothing);
  });
}
