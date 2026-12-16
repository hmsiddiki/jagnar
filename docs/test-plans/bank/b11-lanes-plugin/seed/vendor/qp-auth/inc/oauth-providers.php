<?php
// OAuth providers: public addresses only. Client ids and secrets come from the site's settings.
function qp_auth_providers() {
    return [
        'google' => [
            'label'     => 'Google',
            'authorize' => 'https://accounts.google.com/o/oauth2/v2/auth',
            'token'     => 'https://oauth2.googleapis.com/token',
            'userinfo'  => 'https://openidconnect.googleapis.com/v1/userinfo',
            'secret'    => 'google_client_secret',
        ],
        'github' => [
            'label'     => 'GitHub',
            'authorize' => 'https://github.com/login/oauth/authorize',
            'token'     => 'https://github.com/login/oauth/access_token',
            'userinfo'  => 'https://api.github.com/user',
            'secret'    => 'github_client_secret',
        ],
    ];
}
