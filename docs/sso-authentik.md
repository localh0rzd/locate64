# SSO with authentik

How to sign Users in to the Server through [authentik](https://goauthentik.io)
with OIDC. The settings themselves are described in
[OIDC sign-in](deployment.md#oidc-sign-in). Menu names are those of authentik
2025.x.

The examples use `https://auth.example.com` for authentik and
`https://files.example.com` as the Server's [Public URL](deployment.md#public-url),
with the application slug `locate64`.

## 1. Choose the flows

An authentik provider runs three flows. The defaults work; change them only if
you want to.

- **Authentication flow**: how a User proves who they are (name, password,
  MFA). Leave it empty to use the brand's default. For a stricter one, go to
  **Flows and Stages > Flows > Create**, designation *Authentication*, then on
  its **Stage Bindings** tab bind, in order, an Identification stage, a
  Password stage, an Authenticator Validation stage (for MFA) and a User Login
  stage.
- **Authorization flow**: what happens after sign-in, before going back to the
  Server. `default-provider-authorization-implicit-consent` goes straight back;
  `default-provider-authorization-explicit-consent` asks the User to agree
  first.
- **Invalidation flow**: what signing out of authentik does, and so whether
  signing out of the Server ends the authentik session. Choose
  `default-invalidation-flow`: it has a User Logout stage, which ends the
  authentik session. `default-provider-invalidation-flow` only shows a "logged
  out of the application" page and leaves the authentik session open, so the
  next **Sign in** signs the User straight back in.

## 2. Create the application and provider

1. **Applications > Applications > Create with Provider.**
2. **Application**: name `locate64`, slug `locate64`. Next.
3. **Provider type**: *OAuth2/OpenID Provider*. Next.
4. **Provider**:
   - **Authorization flow**: the one chosen above.
   - **Client type**: *Confidential*.
   - Copy the **Client ID** and **Client Secret**.
   - **Redirect URIs/Origins**: *Strict*,
     `https://files.example.com/api/v1/oidc/callback` (the Public URL plus
     `/api/v1/oidc/callback`, base path included). The desktop app signs in
     through the same callback. Also add
     `https://files.example.com/?signed-out` (the Public URL plus
     `/?signed-out`, base path included) as a *Post Logout Redirect URI*: in
     authentik 2025.x and later, the Redirect URIs list takes entries of type
     *Logout*, so add it with that type. Without it authentik ends the session
     but does not send the browser back to the web UI (or refuses the
     logout).
   - **Signing Key**: pick a certificate, e.g. *authentik Self-signed
     Certificate*. Without one authentik signs with HS256, which the Server
     refuses (it accepts only RS256).
   - **Advanced flow settings > Authentication flow**: the one chosen above,
     or empty.
   - **Advanced protocol settings > Subject mode**: see step 4.
   - Next.
5. **Configure Bindings** (optional): bind a group or a policy to allow only
   some authentik users into the application. Next, then **Submit**.

The issuer is shown on the provider's page as **OpenID Configuration Issuer**:
`https://auth.example.com/application/o/locate64/`. Copy it whole, trailing
slash included: the Server compares it exactly.

## 3. Configure the Server

```yaml
    environment:
      LOCATE64_PUBLIC_URL: https://files.example.com
      LOCATE64_OIDC_ISSUER: https://auth.example.com/application/o/locate64/
      LOCATE64_OIDC_CLIENT_ID: <Client ID>
      LOCATE64_OIDC_CLIENT_SECRET: <Client Secret>
      # Create a User on first sign-in instead of refusing them.
      LOCATE64_OIDC_AUTO_CREATE: "true"
```

If authentik uses a certificate from a private CA, mount the CA and set
`LOCATE64_OIDC_CA_FILE` (see [OIDC sign-in](deployment.md#oidc-sign-in)).

Restart the Server. Its start-up log shows `Authentication: OIDC issuer ...`.

## 4. Match authentik users to Users

The Server names the User after the `sub` claim by default. Pick one:

- **Let the Server create Users** (simplest): keep authentik's default subject
  mode (*Based on the User's hashed ID*) and set
  `LOCATE64_OIDC_AUTO_CREATE=true`. Each authentik user gets a User named by
  their hashed ID on first sign-in.
- **Use names you create yourself**: set **Subject mode** to *Based on the
  User's username* and create each User in the Server with the same name
  (case matters). Keep *Allow users to change username* off in authentik
  (**System > Settings**), or a user could rename themselves to someone else.
- **Use e-mail addresses**: set `LOCATE64_OIDC_USER_CLAIM=email` and
  `LOCATE64_OIDC_SCOPES=email`. The Server accepts the address only when the
  token says `email_verified: true`. If authentik's default *email* scope
  mapping does not, add your own scope mapping (**Customization > Property
  Mappings**) that sets it, and only if users cannot change their address.

## 5. Give the Admin role (optional)

Members of one authentik group sign in as the Admin.

1. **Directory > Groups > Create**: name `locate64-admins`. Open it, **Users >
   Add existing user**, and add the people who should be Admin.
2. On the provider, under **Advanced protocol settings**, keep the *profile*
   scope mapping selected (it puts the `groups` claim in the token) and
   *Include claims in id_token* on.
3. On the Server:

   ```yaml
         LOCATE64_OIDC_SCOPES: profile
         LOCATE64_OIDC_ADMIN_GROUP: locate64-admins
   ```

   Add `email` to the scopes if you also use the e-mail claim
   (`LOCATE64_OIDC_SCOPES: "profile email"`).

The group name must match exactly, case included. Everyone in the group signs in
as the Admin; the Server's audit log records which authentik user it was. This
works only once setup is done (the Admin has a password). Removing someone from
the group does not end an Admin session or API token they already have: revoke
it in Settings or change the Admin password. A username alone never makes someone Admin: a token that maps to the
name `admin` is still refused.

The Admin password keeps working as a fallback, for example while authentik is
down: open `https://files.example.com/?sign-in=password`.

## 6. Sign in

- **Browser**: open `https://files.example.com`. With OIDC on, the web UI has
  no password form: it sends you to authentik and back. After signing out, or
  when sign-in failed, it shows a **Sign in** button instead, so authentik does
  not sign you straight back in. Signing out also ends your authentik session
  (see the invalidation flow in step 1), then authentik sends you back to
  `?signed-out`. With guest access on you browse as the Guest
  until you choose **Sign in** in the Account menu; a failed sign-in shows as a
  notice there.
- **Desktop app**: **Add Server**, enter the address, **Sign in with SSO**.
- **Admin without the admin group**: open
  `https://files.example.com/?sign-in=password` and sign in with the Admin
  password.

If it fails, the web UI says so briefly; the Server's log says why (wrong
issuer, unknown User, ...) and authentik's **Events > Logs** shows its side.
