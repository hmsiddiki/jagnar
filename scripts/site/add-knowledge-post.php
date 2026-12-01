<?php
/**
 * O1-K: adds or updates the short "what's new" post of one knowledge release on jagnar.com (Qlopy, jagnar theme), from
 * the command line only. A normal post in the category "Knowledge" (/category/knowledge), never a release post, so
 * the Download page and changelog are not touched.
 *
 * Lives OUTSIDE the web root on the server, beside add-release.php: /var/www/jagnar.com/private/add-knowledge-post.php.
 *
 *   sudo -u web23 php /var/www/jagnar.com/private/add-knowledge-post.php /var/www/jagnar.com/private/knowledge-3.json
 *
 * The JSON file (written by scripts/release-knowledge.mjs):
 *   { "version": 3, "date": "2026-11-30", "note": "What is new", "items": ["3 free providers", "2 smart responses"] }
 *
 * The post is found by its slug (knowledge-3). Prints what it did.
 */
if (PHP_SAPI !== 'cli') { http_response_code(404); exit; }

$site = getenv('JAGNAR_SITE') ?: '/var/www/jagnar.com/web';
$spec = $argv[1] ?? '';
if ($spec === '' || !is_file($spec)) { fwrite(STDERR, "Usage: php add-knowledge-post.php <knowledge-N.json>   (site: $site)\n"); exit(2); }
$r = json_decode((string)file_get_contents($spec), true);
if (!is_array($r)) { fwrite(STDERR, "Not valid JSON: $spec\n"); exit(2); }

$version = (int)($r['version'] ?? 0);
if ($version < 1) { fwrite(STDERR, "Bad or missing version.\n"); exit(2); }
$date = trim((string)($r['date'] ?? ''));
if (!preg_match('/^\d{4}-\d{2}-\d{2}$/', $date)) { fwrite(STDERR, "Date must be YYYY-MM-DD.\n"); exit(2); }
$note = trim((string)($r['note'] ?? ''));
$items = array_values(array_filter(array_map(static fn($t) => trim((string)$t), (array)($r['items'] ?? [])), 'strlen'));

$h = static fn(string $s): string => htmlspecialchars($s, ENT_QUOTES, 'UTF-8');
$content = '';
if ($note !== '') $content .= '<p>' . $h($note) . '</p>';
if ($items) $content .= '<p>Every Jagnar takes it by itself with its next update check:</p><ul><li>' . implode('</li><li>', array_map($h, $items)) . '</li></ul>';
$title = "Jagnar knowledge $version";
$slug = "knowledge-$version";

if (!defined('QLOPY_INIT')) define('QLOPY_INIT', true);
$cfg = require $site . '/config.php';
$prefix = (string)($cfg['db_table_prefix'] ?? 'qp_');
if (!preg_match('/^[A-Za-z0-9_]*$/', $prefix)) { fwrite(STDERR, "Odd table prefix in config.php.\n"); exit(1); }
$pdo = new PDO('mysql:host=' . $cfg['db_host'] . ';dbname=' . $cfg['db_name'] . ';charset=utf8mb4', $cfg['db_user'], $cfg['db_pass'],
    [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
$posts = $prefix . 'posts';
$terms = $prefix . 'taxonomy_terms';
$links = $prefix . 'post_terms';

$pdo->beginTransaction();
$st = $pdo->prepare("SELECT id FROM $terms WHERE taxonomy = 'category' AND slug = 'knowledge' LIMIT 1");
$st->execute();
$term = (int)$st->fetchColumn();
if ($term === 0) {
    $pdo->prepare("INSERT INTO $terms (taxonomy, term, slug) VALUES ('category', 'Knowledge', 'knowledge')")->execute();
    $term = (int)$pdo->lastInsertId();
}
$st = $pdo->prepare("SELECT id, post_type FROM $posts WHERE slug = ? LIMIT 1");
$st->execute([$slug]);
$row = $st->fetch(PDO::FETCH_ASSOC);
$when = $date . ' 00:00:00';
if (!$row) {
    $pdo->prepare("INSERT INTO $posts (title, slug, content, post_type, author_id, status, visibility, published_at, created_at) VALUES (?, ?, ?, 'post', 0, 'published', 'public', ?, ?)")
        ->execute([$title, $slug, $content, $when, $when]);
    $id = (int)$pdo->lastInsertId();
    $did = "made the post for knowledge $version (post $id, slug $slug)";
} elseif ($row['post_type'] !== 'post') {
    $pdo->rollBack();
    fwrite(STDERR, "The slug $slug is taken by another kind of post.\n");
    exit(1);
} else {
    $id = (int)$row['id'];
    $pdo->prepare("UPDATE $posts SET title = ?, content = ?, published_at = ? WHERE id = ?")->execute([$title, $content, $when, $id]);
    $did = "updated the post for knowledge $version (post $id)";
}
$pdo->prepare("INSERT IGNORE INTO $links (post_id, term_id) VALUES (?, ?)")->execute([$id, $term]);
$pdo->commit();

$cache = $site . '/uploads/page-cache/pages';
$gone = 0;
if (is_dir($cache)) {
    $it = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($cache, FilesystemIterator::SKIP_DOTS), RecursiveIteratorIterator::CHILD_FIRST);
    foreach ($it as $f) { if ($f->isFile() && @unlink($f->getPathname())) $gone++; }
}
echo $did . ($gone ? ", page cache emptied ($gone files)" : '') . "\n";
