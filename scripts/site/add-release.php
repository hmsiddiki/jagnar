<?php
/**
 * Adds or updates one release post on the qanuvi.com site (Qlopy, qanuvi theme), from the command line only.
 *
 * Lives OUTSIDE the web root on the server: /var/www/qanuvi.com/private/add-release.php (ISPConfig's private folder, which
 * nginx never serves). Run it as the site's own user so files it may touch stay the site's:
 *
 *   sudo -u web19 php /var/www/qanuvi.com/private/add-release.php /var/www/qanuvi.com/private/release-0.1.56.json
 *
 * The JSON file (written by the publishing step, see docs/PUBLISH-TO-SITE.md):
 *   {
 *     "version": "0.1.56",                        required
 *     "title":   "Short headline",                 new release: required; existing: kept when left out
 *     "date":    "2026-11-30",                     new release: today when left out; existing: kept when left out
 *     "items":   [{"kind": "added|fixed|changed", "text": "..."}],    existing: kept when left out
 *     "files":   [{"system": "windows|macos|linux|server|other", "label": "Windows installer",
 *                  "file": "Qanuvi_0.1.56_x64-setup.exe", "size": "9.0 MB"}]          replaces the release's Files list
 *   }
 *
 * The release is found by its version (meta release_version); a new one gets slug v0-1-56 and is published at the
 * start of its date. Values are stored the way the admin form stores them (JSON in post meta), with prepared statements.
 * It never deletes a release and never changes another one. Prints what it did.
 */
if (PHP_SAPI !== 'cli') { http_response_code(404); exit; }   // never from a browser, even if copied into the web root

$site = getenv('QANUVI_SITE') ?: '/var/www/qanuvi.com/web';
$spec = $argv[1] ?? '';
if ($spec === '' || !is_file($spec)) { fwrite(STDERR, "Usage: php add-release.php <release.json>   (site: $site, QANUVI_SITE to change)\n"); exit(2); }
$r = json_decode((string)file_get_contents($spec), true);
if (!is_array($r)) { fwrite(STDERR, "Not valid JSON: $spec\n"); exit(2); }

$version = trim((string)($r['version'] ?? ''));
if (!preg_match('/^\d+\.\d+\.\d+([.-][0-9A-Za-z.-]+)?$/', $version)) { fwrite(STDERR, "Bad or missing version.\n"); exit(2); }
$kinds = ['added', 'fixed', 'changed'];
$systems = ['windows', 'macos', 'linux', 'server', 'other'];

$items = null;
if (array_key_exists('items', $r)) {
    $items = [];
    foreach ((array)$r['items'] as $it) {
        $k = strtolower(trim((string)($it['kind'] ?? '')));
        $t = trim((string)($it['text'] ?? ''));
        if ($t === '') continue;
        if (!in_array($k, $kinds, true)) { fwrite(STDERR, "Item kind must be added, fixed or changed: $k\n"); exit(2); }
        $items[] = ['kind' => $k, 'text' => $t];
    }
}
$files = null;
if (array_key_exists('files', $r)) {
    $files = [];
    foreach ((array)$r['files'] as $f) {
        $name = trim((string)($f['file'] ?? ''));
        if ($name === '' || $name !== basename($name) || $name[0] === '.') { fwrite(STDERR, "File must be a plain file name: $name\n"); exit(2); }
        $sys = strtolower(trim((string)($f['system'] ?? 'other')));
        if (!in_array($sys, $systems, true)) $sys = 'other';
        $files[] = ['system' => $sys, 'label' => trim((string)($f['label'] ?? '')), 'file' => $name, 'size' => trim((string)($f['size'] ?? ''))];
    }
}
$date = trim((string)($r['date'] ?? ''));
if ($date !== '' && !preg_match('/^\d{4}-\d{2}-\d{2}$/', $date)) { fwrite(STDERR, "Date must be YYYY-MM-DD.\n"); exit(2); }
$title = trim((string)($r['title'] ?? ''));

if (!defined('QLOPY_INIT')) define('QLOPY_INIT', true);
$cfg = require $site . '/config.php';
$prefix = (string)($cfg['db_table_prefix'] ?? 'qp_');
if (!preg_match('/^[A-Za-z0-9_]*$/', $prefix)) { fwrite(STDERR, "Odd table prefix in config.php.\n"); exit(1); }
$pdo = new PDO('mysql:host=' . $cfg['db_host'] . ';dbname=' . $cfg['db_name'] . ';charset=utf8mb4', $cfg['db_user'], $cfg['db_pass'],
    [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
$posts = $prefix . 'posts';
$meta = $prefix . 'post_meta';

$setMeta = static function (int $id, string $key, $value) use ($pdo, $meta): void {
    $pdo->prepare("DELETE FROM $meta WHERE post_id = ? AND meta_key = ?")->execute([$id, $key]);
    $pdo->prepare("INSERT INTO $meta (post_id, meta_key, meta_value) VALUES (?, ?, ?)")->execute([$id, $key, json_encode($value)]);
};

// the release with this version (meta release_version is stored as a JSON string)
$st = $pdo->prepare("SELECT p.id FROM $posts p JOIN $meta m ON m.post_id = p.id WHERE p.post_type = 'release' AND m.meta_key = 'release_version' AND m.meta_value = ? ORDER BY p.id LIMIT 1");
$st->execute([json_encode($version)]);
$id = (int)$st->fetchColumn();

$pdo->beginTransaction();
if ($id === 0) {
    if ($title === '') { $pdo->rollBack(); fwrite(STDERR, "A new release needs a title.\n"); exit(2); }
    $date = $date !== '' ? $date : date('Y-m-d');
    $slug = 'v' . trim(preg_replace('/[^0-9a-z]+/i', '-', $version), '-');
    $chk = $pdo->prepare("SELECT COUNT(*) FROM $posts WHERE slug = ?");
    $chk->execute([$slug]);
    if ((int)$chk->fetchColumn() > 0) { $pdo->rollBack(); fwrite(STDERR, "The slug $slug is taken by another post.\n"); exit(1); }
    $when = $date . ' 00:00:00';
    $pdo->prepare("INSERT INTO $posts (title, slug, content, post_type, author_id, status, visibility, published_at, created_at) VALUES (?, ?, '', 'release', 0, 'published', 'public', ?, ?)")
        ->execute([$title, $slug, $when, $when]);
    $id = (int)$pdo->lastInsertId();
    $setMeta($id, 'release_version', $version);
    $setMeta($id, 'release_date', $date);
    $setMeta($id, 'release_items', $items ?? []);
    $did = "made release $version (post $id, /changelog/$slug)";
} else {
    if ($title !== '') $pdo->prepare("UPDATE $posts SET title = ? WHERE id = ?")->execute([$title, $id]);
    if ($date !== '') { $setMeta($id, 'release_date', $date); $pdo->prepare("UPDATE $posts SET published_at = ? WHERE id = ?")->execute([$date . ' 00:00:00', $id]); }
    if ($items !== null) $setMeta($id, 'release_items', $items);
    $did = "updated release $version (post $id)";
}
if ($files !== null) $setMeta($id, 'release_files', $files);
$pdo->commit();

// stored pages show the old list: delete the stored pages of core's page cache (uploads/page-cache/pages) when there are any
$cache = $site . '/uploads/page-cache/pages';   // only the stored pages; the cache's own settings file stays
$gone = 0;
if (is_dir($cache)) {
    $it = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($cache, FilesystemIterator::SKIP_DOTS), RecursiveIteratorIterator::CHILD_FIRST);
    foreach ($it as $f) { if ($f->isFile() && @unlink($f->getPathname())) $gone++; }
}
echo $did . ($files !== null ? ', ' . count($files) . ' files listed' : '') . ($gone ? ", page cache emptied ($gone files)" : '') . "\n";
