<?php
/**
 * Plugin Name: QP Auth
 * Description: Sign-in with Google and GitHub, and one-time codes.
 * Version: 1.4.0
 */
if (!defined('ABSPATH')) {
    exit;
}
require_once __DIR__ . '/inc/oauth-providers.php';
require_once __DIR__ . '/inc/rest.php';
