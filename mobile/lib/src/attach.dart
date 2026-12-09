// Step 55: files attached to a message in the phone's chat, as the desktop's agent chat takes them (attachments.rs and
// paste.ts): images the agent sees (PNG, JPEG, GIF, WebP up to 5 MB) and text or code files it reads (up to 200 KB).
// Zip files, other binaries and bigger files are refused in plain words. They go to the master with agent_start's
// `files`, the same way the desktop sends them.

import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';

const maxImageBytes = 5 * 1024 * 1024;
const maxTextBytes = 200 * 1024;

const _imageTypes = {
  'png': 'image/png',
  'jpg': 'image/jpeg',
  'jpeg': 'image/jpeg',
  'gif': 'image/gif',
  'webp': 'image/webp',
};
const _otherImages = {'heic', 'heif', 'bmp', 'tif', 'tiff', 'ico', 'avif', 'raw', 'dng'};
const _archives = {'zip', 'rar', '7z', 'tar', 'gz', 'tgz', 'bz2', 'xz', 'zst', 'jar', 'apk', 'aab', 'ipa'};

/// A file going with a message: `kind` is "image" (data in base64) or "text" (data is the text).
class Attachment {
  const Attachment({required this.name, required this.kind, required this.mediaType, required this.data});
  final String name;
  final String kind;
  final String mediaType;
  final String data;

  Map<String, Object?> toJson() => {'name': name, 'kind': kind, 'mediaType': mediaType, 'data': data};
}

/// An attachment, or why the file cannot go ([refused]).
typedef Attached = ({Attachment? attachment, String? refused});

String _ext(String name) {
  final dot = name.lastIndexOf('.');
  return dot < 0 ? '' : name.substring(dot + 1).toLowerCase();
}

/// The image type of a picked or pasted file, by its media type or else its name.
String? imageTypeOf(String name, [String? mediaType]) {
  if (mediaType != null && _imageTypes.containsValue(mediaType)) return mediaType;
  return _imageTypes[_ext(name)];
}

/// Refused before reading when the size alone says no (a picked file's known size), else null.
String? refusedBySize(String name, int size, [String? mediaType]) {
  if (imageTypeOf(name, mediaType) != null) {
    return size > maxImageBytes ? '$name is over 5 MB; pick a smaller image.' : null;
  }
  if (_archives.contains(_ext(name))) return null; // said by attachmentOf, in its own words
  return size > maxTextBytes ? '$name is over 200 KB; attach a smaller part, or mention it from the project.' : null;
}

/// A file's bytes as an attachment, or why it cannot go.
Attached attachmentOf(String name, Uint8List bytes, {String? mediaType}) {
  Attached no(String why) => (attachment: null, refused: why);
  final ext = _ext(name);
  final image = imageTypeOf(name, mediaType);
  if (image != null) {
    if (bytes.length > maxImageBytes) return no('$name is over 5 MB; pick a smaller image.');
    return (
      attachment: Attachment(name: name, kind: 'image', mediaType: image, data: base64Encode(bytes)),
      refused: null,
    );
  }
  if (_otherImages.contains(ext) || (mediaType?.startsWith('image/') ?? false)) {
    return no('$name: only PNG, JPEG, GIF and WebP images can be attached.');
  }
  if (_archives.contains(ext)) return no('$name is an archive; zip and other archives cannot be attached.');
  if (bytes.length > maxTextBytes) {
    return no('$name is over 200 KB; attach a smaller part, or mention it from the project.');
  }
  final String text;
  try {
    text = utf8.decode(bytes);
  } on FormatException {
    return no('$name is not text or an image (PNG, JPEG, GIF, WebP); it cannot be attached.');
  }
  if (text.contains('\u0000')) {
    return no('$name is not text or an image (PNG, JPEG, GIF, WebP); it cannot be attached.');
  }
  return (attachment: Attachment(name: name, kind: 'text', mediaType: '', data: text), refused: null);
}

/// A name for an image pasted from the keyboard (its own when it has one, else "Pasted image N.png").
String pastedName(String uri, String mediaType, int n) {
  final last = Uri.tryParse(uri)?.pathSegments.lastOrNull ?? '';
  if (last.contains('.') && imageTypeOf(last) != null) return last;
  final ext = _imageTypes.entries.firstWhere((e) => e.value == mediaType, orElse: () => const MapEntry('png', '')).key;
  return 'Pasted image $n.$ext';
}

/// A file the picker gave: its name, its size when known, and its bytes when read.
typedef PickedFile = ({String name, int? size, Future<Uint8List> Function() read});

/// Opens the phone's own file picker (several files at once); tests put their own in its place.
Future<List<PickedFile>> Function() pickFiles = () async => [
  for (final f in await FilePicker.pickFiles()) (name: f.name, size: f.lengthSync(), read: f.readAsBytes),
];
