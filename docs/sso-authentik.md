# SSO with authentik

Configure OIDC in authentik (2025.x) and locate64. The examples use
`https://auth.example.com` for authentik and `https://files.example.com` as
locate64's [Public URL](deployment.md#public-url).

## 1. Choose the flows

- **Authentication:** leave empty to use the brand's default flow. For a custom
  flow, bind Identification, Password, Authenticator Validation (MFA), and
  User Login stages in order.
- **Authorization:** `default-provider-authorization-implicit-consent` skips
  consent; `default-provider-authorization-explicit-consent` asks for it.
- **Invalidation:** `default-provider-invalidation-flow` displays authentik's
  logout page and offers to log out of authentik; `default-invalidation-flow`
  ends the authentik session immediately.

## 2. Create the application and provider

In **Applications > Applications > Create with Provider**:

1. Name and slug `locate64`, provider type **OAuth2/OpenID Provider**.
2. Select the flows above and client type **Confidential**. Copy Client ID
   and Client Secret.
3. Set strict Redirect URIs/Origins to
   `https://files.example.com/api/v1/oidc/callback` (include the base path if
   configured). The desktop app uses the same callback.
4. Select a Signing Key certificate to produce RS256 ID tokens. Set Subject
   mode as described below.
5. Optionally bind a group or policy to restrict access, then save.

Copy the provider's **OpenID Configuration Issuer**, including its trailing
slash, e.g. `https://auth.example.com/application/o/locate64/`.

## 3. Configure the Server

```yaml
environment:
  LOCATE64_PUBLIC_URL: https://files.example.com
  LOCATE64_OIDC_ISSUER: https://auth.example.com/application/o/locate64/
  LOCATE64_OIDC_CLIENT_ID: <Client ID>
  LOCATE64_OIDC_CLIENT_SECRET: <Client Secret>
  LOCATE64_OIDC_AUTO_CREATE: "true"
```

Mount and set `LOCATE64_OIDC_CA_FILE` when using a private CA. Restart the
Server and check its OIDC startup log. See [OIDC settings](environment.md#oidc-sign-in)
for all options.

## 4. Match authentik users to Users

| Method | Configuration |
|---|---|
| Hashed ID (`sub`, default) | Keep authentik's default Subject mode. Enable `LOCATE64_OIDC_AUTO_CREATE` to create Users automatically. |
| Username | Set Subject mode to the username and create matching Users in locate64. Disable user-controlled username changes in authentik. |
| Email | Set `LOCATE64_OIDC_USER_CLAIM=email` and `LOCATE64_OIDC_SCOPES=email`. Include `email_verified: true` in the ID token and prevent untrusted address changes. |

Usernames and group names are case-sensitive. If customizing email scope
mappings, configure them in **Customization > Property Mappings**.

## 5. Give the Admin role (optional)

1. Create a group named `locate64-admins` in **Directory > Groups** and add
   only administrators.
2. In the provider's advanced protocol settings, include the `profile` scope
   mapping and enable **Include claims in id_token** to expose the groups claim.
3. Configure the Server:

   ```yaml
   LOCATE64_OIDC_SCOPES: profile
   LOCATE64_OIDC_ADMIN_GROUP: locate64-admins
   ```

Use `"profile email"` when matching by email. This grants full Admin access
once first-run setup is complete. Revoke active sessions/tokens when removing
Admin access from a provider user. The password fallback is always available
at `https://files.example.com/?sign-in=password`.

## 6. Sign in

Open the web UI, or choose **Add Server > Sign in with SSO** in the desktop app.
The browser redirects to authentik. Sign-out follows the invalidation flow;
Guest access allows browsing until the User chooses Sign in. For problems,
check the Server logs and authentik's **Events > Logs**.
