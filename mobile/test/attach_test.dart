import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/src/attach.dart';

Uint8List bytes(String s) => Uint8List.fromList(utf8.encode(s));

void main() {
  group('what the phone chat attaches (step 55)', () {
    test('text and code files go as text', () {
      for (final name in ['index.php', 'notes.txt', 'app.js', 'Makefile', 'style.css']) {
        final a = attachmentOf(name, bytes('<?php echo "hi";'));
        expect(a.refused, isNull, reason: name);
        expect((a.attachment!.kind, a.attachment!.data), ('text', '<?php echo "hi";'));
      }
    });

    test('PNG, JPEG, GIF and WebP go as images in base64', () {
      final png = Uint8List.fromList([0x89, 0x50, 0x4e, 0x47, 1, 2, 3]);
      final a = attachmentOf('shot.PNG', png).attachment!;
      expect((a.kind, a.mediaType, a.data), ('image', 'image/png', base64Encode(png)));
      expect(attachmentOf('photo.jpeg', png).attachment!.mediaType, 'image/jpeg');
      expect(attachmentOf('Pasted image 1.png', png, mediaType: 'image/webp').attachment!.mediaType, 'image/webp');
      expect(a.toJson(), {'name': 'shot.PNG', 'kind': 'image', 'mediaType': 'image/png', 'data': base64Encode(png)});
    });

    test('zip, binaries, other images and big files are refused in plain words', () {
      expect(attachmentOf('site.zip', bytes('PK')).refused, contains('zip and other archives cannot be attached'));
      expect(attachmentOf('app.apk', bytes('x')).refused, contains('archive'));
      expect(
        attachmentOf('tool.bin', Uint8List.fromList([0xff, 0xfe, 0x00, 0x81])).refused,
        contains('is not text or an image'),
      );
      expect(attachmentOf('nul.dat', Uint8List.fromList([65, 0, 66])).refused, contains('is not text'));
      expect(attachmentOf('IMG_1.HEIC', bytes('x')).refused, contains('only PNG, JPEG, GIF and WebP'));
      expect(attachmentOf('big.txt', Uint8List(maxTextBytes + 1)).refused, contains('over 200 KB'));
      expect(attachmentOf('big.png', Uint8List(maxImageBytes + 1)).refused, contains('over 5 MB'));
      expect(attachmentOf('ok.txt', Uint8List.fromList(List.filled(maxTextBytes, 65))).refused, isNull);
    });

    test('a known size refuses before the file is read', () {
      expect(refusedBySize('movie.txt', maxTextBytes + 1), contains('over 200 KB'));
      expect(refusedBySize('photo.jpg', maxImageBytes + 1), contains('over 5 MB'));
      expect(refusedBySize('photo.jpg', maxImageBytes), isNull);
      expect(refusedBySize('site.zip', 1 << 30), isNull, reason: 'said as an archive, not by size');
    });

    test('a pasted image keeps its own name, else is numbered', () {
      expect(pastedName('content://kbd/files/cat.gif', 'image/gif', 1), 'cat.gif');
      expect(pastedName('content://kbd/item/42', 'image/jpeg', 2), 'Pasted image 2.jpg');
      expect(pastedName('', 'image/png', 3), 'Pasted image 3.png');
    });
  });
}
