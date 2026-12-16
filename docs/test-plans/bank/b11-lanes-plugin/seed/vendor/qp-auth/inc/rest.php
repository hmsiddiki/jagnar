<?php
// REST routes. 'token' below is the route that checks a one-time code, not a secret.
function qp_auth_routes() {
    return [
        'login'  => 'qp-auth/v1/login',
        'token'  => 'qp-auth/v1/verify',
        'logout' => 'qp-auth/v1/logout',
    ];
}
