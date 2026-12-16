# SSO, Duo and WebAuthn: source research (Task 8)

Date: 2026-12-16. Source research only. No real SSO, Duo or WebAuthn account was
available. Every claim below cites source code. Items that only a live run can settle are
marked **needs live test in Task 9**.

Source revisions read:

- `bitwarden/clients` at `94cf7434ab1b0c14160f1310b894f8f3f51ff77a` (main, 2026-12-16).
- `bitwarden/server` at `1115778cd68190375a909d700483ba70c0d7e9bd` (main, 2026-12-15).

Short names below: `clients:` and `server:` followed by the path in that repository.

## 1. SSO

### 1.1 Allowed redirect URIs

`server:src/Identity/IdentityServer/StaticClientStore.cs`, `BuildConfig`:

| client_id | RedirectUris |
|---|---|
| `cli` | `LocalhostPortUris()` only |
| `desktop` | `bitwarden://sso-callback` and `LocalhostPortUris()` |
| `web`, `browser` | `{vault}/sso-connector.html` |
| `connector` (Directory Connector) | `LocalhostPortUris()` and `bwdc://sso-callback` |

```csharp
private static IEnumerable<string> LocalhostPortUris() =>
    Enumerable.Range(8065, 6).Select(p => $"http://localhost:{p}");
```

Result: **both `cli` and `desktop` accept `http://localhost:8065` to
`http://localhost:8070`**. The host is the literal `localhost`, not `127.0.0.1`. All
clients use `RequirePkce = true` and `RequireClientSecret = false`
(`server:src/Identity/IdentityServer/ApiClient.cs`).

Whether the server really accepts the `desktop` client with a localhost redirect, with no
other check, **needs live test in Task 9**. The source shows no other check.

### 1.2 Port range and listener (official CLI)

`clients:apps/cli/src/auth/commands/login.command.ts`, `openSsoPrompt`:

- It tries ports 8065 to 8070 in order (`for (let port = 8065; port <= 8070; port++)`).
- It listens on host `"localhost"`.
- The redirect URI is `"http://localhost:" + port`.
- The callback reads `code` and `state` from the query. On a bad request it answers
  400 and stops (`callbackServer.close(() => reject())`).

QuickVault deviates on purpose:

- It binds the loopback addresses only, never a wildcard. See 1.2.1.
- It answers 404 or 405 to other paths and methods. It answers 400 to `GET /` without a
  code, and to a request with a foreign state. It keeps waiting until a valid callback,
  an IdP `error` with our state, or the timeout. A foreign state does not end the login.

### 1.2.1 Found in review: IPv6 loopback and `SO_REUSEADDR`

The first version bound only `127.0.0.1:P` with tokio's `TcpListener::bind`. This had two
problems:

- The redirect is `http://localhost:<port>`, and Chrome and Safari try `::1` first. A
  process on `[::1]:P`, or on a dual-stack `[::]:P` (Mattermost listens on `:8065` by
  default), gets the browser's callback. The login then hangs until the timeout.
- tokio and std set `SO_REUSEADDR` on Unix. With it, a bind to `127.0.0.1:P` succeeds
  while another socket holds `[::]:P` or `0.0.0.0:P`. So the busy-port check did not see
  these ports. Before the fix, the new unit tests showed this: the listener took the held
  port in the `[::1]`, `[::]` and `0.0.0.0` cases.

The fix (`SsoListener::bind` in `crates/quickvault-core/src/api/sso.rs`):

- Bind `127.0.0.1:P` and `[::1]:P`, both without `SO_REUSEADDR`, and accept on both.
- A port is busy if either bind fails.
- Skip `[::1]` only when the machine cannot bind `[::1]:0` (IPv6 off). The code detects
  this and does not guess.

Unit tests cover the held `[::1]:P`, `[::]:P` and `0.0.0.0:P` cases and a callback over
`[::1]`. They use free high ports, not 8065-8070. Browser behaviour on a machine with a
real Mattermost on 8065 **needs live test in Task 9**.

The port range is the same as the brief (8065 to 8070). There is no deviation.

### 1.3 SSO URL format

`clients:libs/common/src/auth/sso-login/sso-url.service.ts`, `buildSsoUrl`:

```
webAppUrl + "/#/sso?clientId=" + clientType + "&redirectUri=" + encodeURIComponent(redirectUri)
  + "&state=" + state + "&codeChallenge=" + codeChallenge
  [+ "&email=" + encodeURIComponent(email)] [+ "&identifier=" + encodeURIComponent(orgSsoIdentifier)]
```

This is the brief format. Differences from the brief:

- `email` and `identifier` are optional. The CLI passes `email = null`
  (`login.command.ts`, `buildSsoUrl(webUrl, ClientType.Cli, ..., null, orgSsoIdentifier)`).
  QuickVault leaves out each one when it is empty.
- PKCE in the CLI (`makeSsoPromptData`) uses a 64-character random password
  (letters and digits) as the verifier, and `base64url(sha256(verifier))` as the challenge.
  QuickVault uses 64 random bytes in base64url (86 characters), as the brief says. RFC 7636
  allows 43 to 128 characters from the unreserved set, so both are valid.
- The state in the CLI is a 64-character random password. QuickVault uses 32 random bytes
  in base64url (256 bits).

### 1.4 State suffix: a deviation from the brief

`clients:libs/auth/src/angular/sso/sso.component.ts`, `buildAuthorizeUrl`:

```ts
// Add Organization Identifier to state
state += `_identifier=${this.identifier}`;
```

The web vault adds `_identifier=<org>` to the state before it calls
`/connect/authorize`. The identity server then returns this longer state to the
localhost callback. The official CLI therefore compares only the part before
`_identifier=` (`checkState` in `login.command.ts`). An exact comparison, as in the brief,
would reject every real callback. QuickVault follows the CLI (`state_matches` in
`crates/quickvault-core/src/api/sso.rs`).

### 1.5 Token request

`SsoLoginCredentials(code, codeVerifier, redirectUri, orgIdentifier, ..., twoFactor)` in
`login.command.ts` goes to the `authorization_code` grant. QuickVault sends
`grant_type=authorization_code`, `code`, `code_verifier`,
`redirect_uri=http://localhost:<port>`, `scope=api offline_access`, `client_id` and the
device fields (`ApiClient::login_sso_code` / `login_sso_code_with`).

For the second factor, the official client sends the same `code` again with the
two-factor fields (`logInTwoFactor` repeats the stored token request). QuickVault does the
same. Whether the server accepts the same authorization code a second time after a
`TwoFactorRequired` answer **needs live test in Task 9**.

For Email 2FA after SSO there is no password hash. The server sends
`SsoEmail2faSessionToken` and `Email` with the challenge when Email is enabled
(`server:src/Identity/IdentityServer/RequestValidators/TwoFactorAuthenticationValidator.cs`,
lines 113-123). `two-factor/send-email-login` accepts `SsoEmail2FaSessionToken`
(`server:src/Api/Auth/Models/Request/TwoFactorRequestModels.cs`, line 255). QuickVault
reads both values into `TwoFactorChallenge` and sends them with
`ApiClient::send_email_login_code_sso`.

### 1.6 Account types the probe cannot finish

The probe asks for the master password after SSO. Accounts that use trusted device
encryption (TDE) or Key Connector have no master password, so the probe cannot decrypt
them. The official CLI also refuses some of these accounts
(`validateSsoUserHasCliSupportedDecryptionPath` in `login.command.ts`). Out of scope for
Plan 1.

## 2. Duo (provider 2) and Organization Duo (provider 6)

### 2.1 What the official CLI does

`clients:apps/cli/src/platform/services/cli-platform-utils.service.ts`:
`supportsDuo()` returns `false` and `supportsWebAuthn()` returns `false`.
`clients:libs/common/src/auth/two-factor/services/default-two-factor.service.ts`,
`getSupportedProviders`, offers Duo and WebAuthn only when these return `true`. **The
official CLI does not support Duo or WebAuthn.** Any path below is QuickVault's own path.

### 2.2 How the server builds the Duo redirect

`server:src/Core/Auth/Identity/TokenProviders/DuoUniversalTokenService.cs`,
`BuildDuoTwoFactorRedirectUri`:

- It reads the `Bitwarden-Client-Name` request header. An absent or unknown value counts
  as `web`.
- `mobile`: `{vault}/duo-redirect-connector.html?client=mobile&deeplinkScheme=<https|bitwarden>`.
- `desktop`: `{vault}/duo-redirect-connector.html?client=desktop&deeplinkScheme=bitwarden`.
- All other clients: `{vault}/duo-redirect-connector.html?client=<name>`.

The challenge carries `TwoFactorProviders2["2"] = {"Host": ..., "AuthUrl": ...}`
(`TwoFactorAuthenticationValidator.cs`, `BuildTwoFactorParams`, case `Duo`).
Organization Duo uses key `"6"` with the same fields.

QuickVault sends no `Bitwarden-Client-Name` header. The server therefore uses
`client=web`, for both `cli` and `desktop` client ids.

Do not add a `Bitwarden-Client-Name` header to any request. The Duo path below needs
`client=web`. With `desktop` (or `mobile`) the server switches the Duo redirect to
`bitwarden://`. The token request code in `crates/quickvault-core/src/api/identity.rs`
(`post_token_form`) carries the same warning.

### 2.3 What the connector page does

`clients:apps/web/src/connectors/duo-redirect.ts`:

- `client === "web"`: it posts `{code, state}` on a `BroadcastChannel("duoResult")` and
  shows "You successfully logged in".
- `client === "browser"`: `window.postMessage`.
- `client === "mobile"`: it navigates to the deep link.
- `client === "desktop"`: it navigates to `bitwarden://duo-callback?code=..&state=..`.

For `client=web` there is no `bitwarden://` link. The page address keeps `code` and
`state` in its query string.

### 2.4 Token format

`DuoUniversalTokenService.cs`, `ValidateDuoUniversalTokenAsync`: `token.Split("|")`, then
`authCode = parts[0]` and `state = parts[1]`. The two-factor token is `code|state`.

### 2.5 Verdict for Duo: path found, no `bitwarden://`

1. Read `AuthUrl` from `TwoFactorProviders2["2"]` (or `"6"`).
2. Check it like `redirectToDuoFrameless` in `duo-redirect.ts`: https, no credentials, no
   port, host `api-<alnum>.duosecurity.com` or `.duofederal.com`, path
   `/oauth/v1/authorize`.
3. Open it in the browser. Do not print it: the Duo request names the user.
4. The user finishes Duo. The browser lands on
   `{vault}/duo-redirect-connector.html?client=web&code=..&state=..`.
5. The user copies the full address and pastes it into the probe. The probe reads it
   without echo.
6. The probe sends `twoFactorToken=code|state` with `twoFactorProvider=2` (or 6).

Implemented in `qv-probe` (`duo_auth_url`, `parse_duo_result`). A localhost callback is
not possible: the server builds the Duo redirect from `GlobalSettings.BaseServiceUri.Vault`,
not from the request.

Open points, **needs live test in Task 9**:

- Does Duo accept the flow with `client=web`, and does the connector page keep `code` and
  `state` in the address bar after it runs?
- Does the server accept `code|state` from a `cli` or `desktop` token request? The source
  shows no check on the client id.
- Vaultwarden has its own Duo code. Its redirect URI is not checked here.

## 3. WebAuthn (provider 7)

### 3.1 Constraints

The assertion must run on a page whose origin matches the relying party. The server sets
`ServerDomain` to the vault host and accepts the vault origin
(`server:src/SharedWeb/Utilities/ServiceCollectionExtensions.cs`, `AddFido2`, lines
633-646). So a localhost page cannot run the assertion. Only the vault's connector page can.

### 3.2 Return paths of `webauthn-connector.html`

`clients:apps/web/src/connectors/webauthn.ts`:

- `parent` set (v1, the iframe flow): it sends `parent.postMessage("success|" + data,
  postMessageOrigin)`. On cloud hosts, `resolvePostMessageOrigin` returns the vault origin
  (`clients:apps/web/src/connectors/common.ts`, `isKnownCloudOrigin`). A localhost parent
  page would not get the message. **Not usable on cloud.**
- `mobile: true` or a legacy `callbackUri` in the data and no `deeplinkScheme`: it
  navigates to `bitwarden://webauthn-callback?data=..`. **Not allowed.**
- `deeplinkScheme` query parameter set (v2): `resolveWebauthnCallbackUri` calls
  `buildMobileDeeplinkUriFromParam("webauthn")`. With `deeplinkScheme=https` it returns
  `https://<appLinkHost>/webauthn-callback`. `appLinkHost` follows the vault host:
  `bitwarden.com`, `bitwarden.eu`, `bitwarden.pw` or `bitwarden-gov.com`. Any other vault
  host (for example a self-hosted server) falls back to `bitwarden.com`. On success the
  page navigates to `https://<appLinkHost>/webauthn-callback?data=<url-encoded assertion
  JSON>`, for example `https://bitwarden.com/webauthn-callback?data=..` for the US cloud.
  On error it navigates to `...?error=<message>`.

`clients:apps/web/src/connectors/webauthn-fallback.ts` (Firefox fallback) posts to its
own window for the browser extension. **Not usable.**

### 3.3 Checked on 2026-12-16 (plain HTTP requests, no account)

- `https://vault.bitwarden.com/webauthn-connector.html` returns 200.
- `https://bitwarden.com/webauthn-callback?data=x` returns 301 to
  `https://bitwarden.com/webauthn-callback/?data=x`. The query is kept. That page is a 404
  page, so it runs no app logic, but the address bar keeps `data`.
- `https://bitwarden.com/.well-known/apple-app-site-association` lists only
  `/redirect-connector.*` for the iOS apps. `webauthn-callback` is not handed to an app
  on macOS.
- Local Vaultwarden 1.37.5 serves `webauthn-connector.html`,
  `duo-redirect-connector.html` and `sso-connector.html` (all 200).

### 3.4 Verdict for WebAuthn: path found, no `bitwarden://`, with a privacy cost

1. Build `{vault}/webauthn-connector.html?data=<base64(JSON)>&deeplinkScheme=https`.
   The JSON is `{"data": "<TwoFactorProviders2['7'] as a JSON string>", "headerText",
   "btnText", "btnReturnText"}`, as `parseParametersV2` reads it.
2. Encode `+` as `%2B` in the query: `getQsParam` turns a literal `+` into a space.
3. Open it in the browser. The user clicks the button. The page waits for a click in
   this mode (`mobileResponse`).
4. The browser lands on `https://<appLinkHost>/webauthn-callback/?data=..` (`bitwarden.com`
   for the US cloud and as the fallback). The user copies
   the address and pastes it into the probe (read without echo).
5. The probe sends the `data` JSON as `twoFactorToken` with `twoFactorProvider=7`. The
   server deserializes it as `AuthenticatorAssertionRawResponse`
   (`server:src/Core/Auth/Identity/TokenProviders/WebAuthnTokenProvider.cs`,
   `ValidateAsync`).

Implemented in `qv-probe` (`webauthn_connector_url`, `parse_webauthn_result`).

Costs and open points:

- The assertion goes to `<appLinkHost>` (a Bitwarden site) in a URL, so it can land in
  that site's logs.
  It is bound to a one-time server challenge, so a replay later fails. For a self-hosted
  vault, the assertion still goes to `bitwarden.com`, because `appLinkHost` falls back to
  `bitwarden.com`. The product must tell the user this, or must not offer this path for
  self-hosted servers. The probe does the first: for a self-hosted server it prints a
  warning and goes on only after the user types `yes`. Any other answer gives
  `error: webauthn declined` (`webauthn_consent` in `crates/qv-probe/src/main.rs`).
- This mode is meant for mobile apps. Bitwarden can change it without notice.
- Does the server accept this assertion from a `cli` or `desktop` token request? **Needs
  live test in Task 9.**
- Do Safari, Chrome and Firefox on macOS keep the address after
  `document.location.replace`? **Needs live test in Task 9.**
- Does Vaultwarden accept the assertion in this format? **Needs live test in Task 9.**

## 4. Summary

| Item | Verdict | Without `bitwarden://` |
|---|---|---|
| SSO, `cli` | Allowed: `http://localhost:8065-8070` | Yes (listener) |
| SSO, `desktop` | Allowed: `http://localhost:8065-8070` and `bitwarden://sso-callback` | Yes (listener) |
| Duo / Org Duo | Copy-paste of the connector page address, token `code\|state` | Yes |
| WebAuthn | Connector v2 with `deeplinkScheme=https`, copy-paste of the `bitwarden.com/webauthn-callback` address | Yes, with the privacy cost above |
| YubiKey OTP | Not researched (not in scope) | Not supported in the probe |
