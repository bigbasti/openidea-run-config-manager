// Form of the HTTP Request type: `getFormSchema` of the VS Code extension's
// `src/adapters/http-request/HttpRequestAdapter.ts`, copied verbatim except for the assert script and
// the response sink (see `src/adapters/http_request/mod.rs`: no JS sandbox, no side panel here).
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField } from './sharedFields';

const VAR_SYNTAX_HINT =
  'Supports `${env:VAR}` (from `.env` files / process env), `${workspaceFolder}`, and `${userHome}`. Unresolved variables expand to an empty string at request time. ' +
  'Placeholders `{NAME:DEFAULT}` (e.g. `https://api-{ENV:dev}.example.com`) are asked for when the request runs from the tree, prefilled with the last value used; other starts use the last value or the default.';

export const ASSERT_NOTICE = "Assert scripts aren't run in OpenIDEA yet \u2014 this request passes on any 2xx.";

export function httpRequestSchema(context: Record<string, unknown>): FormSchema {
  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My API call',
        help: 'Display name shown in the sidebar.',
        examples: ['Health check', 'Create user', 'Refresh OAuth token'],
      },
    ],
    typeSpecific: [
      // ------- Method + URL on one row ----------------------------------
      // Method is the narrow field; URL is the partner that expands
      // to fill the row.
      {
        kind: 'select',
        key: 'typeOptions.method',
        label: 'Method',
        options: [
          { value: 'GET', label: 'GET' },
          { value: 'POST', label: 'POST' },
          { value: 'PUT', label: 'PUT' },
          { value: 'PATCH', label: 'PATCH' },
          { value: 'DELETE', label: 'DELETE' },
          { value: 'HEAD', label: 'HEAD' },
          { value: 'OPTIONS', label: 'OPTIONS' },
          { value: 'CUSTOM', label: 'Custom…' },
        ],
        inlineWith: 'next',
        help: 'HTTP method. Pick CUSTOM to type a non-standard verb (rare — useful for WebDAV / PROPFIND).',
      },
      {
        kind: 'text',
        key: 'typeOptions.url',
        label: 'URL',
        required: true,
        placeholder: 'https://api.example.com/users',
        help: 'Full URL including scheme. Query parameters can be added inline or via the editor below — both work, the editor entries are appended after any inline `?...`. ' + VAR_SYNTAX_HINT,
        examples: [
          'https://api.example.com/v1/users',
          '${env:API_BASE}/health',
          'http://localhost:8080/actuator/info',
        ],
      },
      {
        kind: 'text',
        key: 'typeOptions.customMethod',
        label: 'Custom method',
        required: true,
        placeholder: 'PROPFIND',
        dependsOn: { key: 'typeOptions.method', equals: 'CUSTOM' },
        help: 'Verb sent on the wire. Uppercase by convention; we don\'t alter it.',
      },

      // ------- Query params ------------------------------------------------
      {
        kind: 'kvList',
        key: 'typeOptions.queryParams',
        label: 'Query parameters',
        help:
          'Appended to the URL as `?key=value&...`. Toggle the checkbox on each row to disable a param without removing it.\n\n' +
          'Both keys and values support `${VAR}` interpolation.\n\n' +
          VAR_SYNTAX_HINT,
      },

      // ------- Headers -----------------------------------------------------
      {
        kind: 'httpHeaders',
        key: 'typeOptions.headers',
        label: 'Headers',
        help:
          'Custom HTTP headers. `Content-Type` is inferred from the body kind below (`application/json`, `application/x-www-form-urlencoded`, etc.) — overriding it here wins.\n\n' +
          '`Authorization` is set automatically from the **Auth** section unless you add it here.\n\n' +
          VAR_SYNTAX_HINT,
      },

      // ------- Auth --------------------------------------------------------
      {
        kind: 'select',
        key: 'typeOptions.authKind',
        label: 'Authentication',
        options: [
          { value: 'none', label: 'No auth' },
          { value: 'basic', label: 'Basic (username + password)' },
          { value: 'bearer', label: 'Bearer token' },
          { value: 'apiKey', label: 'API key' },
          { value: 'oauth-client-credentials', label: 'OAuth 2 — client credentials' },
        ],
        help:
          'How to authenticate. Adds the right `Authorization` header (or query param for API key) automatically.\n\n' +
          '**OAuth client credentials** performs an extra `POST` to the token endpoint at run time, then uses the returned `access_token` as a Bearer on the actual request.',
      },
      {
        kind: 'text',
        key: 'typeOptions.authBasic.username',
        label: 'Username',
        dependsOn: { key: 'typeOptions.authKind', equals: 'basic' },
        help: 'Username for HTTP Basic auth. ' + VAR_SYNTAX_HINT,
      },
      {
        kind: 'text',
        key: 'typeOptions.authBasic.password',
        label: 'Password',
        dependsOn: { key: 'typeOptions.authKind', equals: 'basic' },
        help: 'Password for HTTP Basic auth. Stored in run.json — use ${env:PASSWORD} to read from your environment instead.',
      },
      {
        kind: 'text',
        key: 'typeOptions.authBearer.token',
        label: 'Token',
        dependsOn: { key: 'typeOptions.authKind', equals: 'bearer' },
        help: 'Sent as `Authorization: Bearer <token>`. Use ${env:TOKEN} or a .env file to keep secrets out of run.json.',
        examples: ['${env:GITHUB_TOKEN}', 'eyJhbGciOiJI...'],
      },
      {
        kind: 'text',
        key: 'typeOptions.authApiKey.name',
        label: 'Key name',
        dependsOn: { key: 'typeOptions.authKind', equals: 'apiKey' },
        help: 'Name of the header / query parameter. Common: `X-API-Key`, `apikey`, `api_key`.',
        examples: ['X-API-Key', 'apikey'],
      },
      {
        kind: 'text',
        key: 'typeOptions.authApiKey.value',
        label: 'Key value',
        dependsOn: { key: 'typeOptions.authKind', equals: 'apiKey' },
        help: 'The secret. Use ${env:VAR} so the value never lands in source control.',
      },
      {
        kind: 'select',
        key: 'typeOptions.authApiKey.location',
        label: 'Add to',
        options: [
          { value: 'header', label: 'Request header' },
          { value: 'query', label: 'Query parameter' },
        ],
        dependsOn: { key: 'typeOptions.authKind', equals: 'apiKey' },
        help: 'Where the API key lands. Most APIs want a header; some legacy services expect a query parameter.',
      },
      // ------- OAuth 2 client credentials --------------------------------
      {
        kind: 'text',
        key: 'typeOptions.authOAuthClientCredentials.tokenUrl',
        label: 'Token endpoint URL',
        required: true,
        placeholder: 'https://auth.example.com/oauth2/token',
        dependsOn: { key: 'typeOptions.authKind', equals: 'oauth-client-credentials' },
        help:
          'The OAuth 2 token endpoint to call before the actual request.\n\n' +
          'The runner `POST`s `grant_type=client_credentials` here, reads `access_token` from the JSON response, and uses it as a Bearer token.\n\n' +
          VAR_SYNTAX_HINT,
      },
      {
        kind: 'text',
        key: 'typeOptions.authOAuthClientCredentials.clientId',
        label: 'Client ID',
        required: true,
        dependsOn: { key: 'typeOptions.authKind', equals: 'oauth-client-credentials' },
        help: 'OAuth client identifier issued by your authorization server. ' + VAR_SYNTAX_HINT,
      },
      {
        kind: 'text',
        key: 'typeOptions.authOAuthClientCredentials.clientSecret',
        label: 'Client secret',
        dependsOn: { key: 'typeOptions.authKind', equals: 'oauth-client-credentials' },
        help: 'OAuth client secret. Use ${env:VAR} so the secret never lands in run.json. Some servers issue public clients with no secret — leave blank in that case.',
      },
      {
        kind: 'text',
        key: 'typeOptions.authOAuthClientCredentials.scope',
        label: 'Scope (optional)',
        placeholder: 'read:users write:users',
        dependsOn: { key: 'typeOptions.authKind', equals: 'oauth-client-credentials' },
        help: 'Space-separated scopes added to the token request as `scope=…`. Leave blank to omit.',
      },
      {
        kind: 'select',
        key: 'typeOptions.authOAuthClientCredentials.clientAuth',
        label: 'Send client credentials in',
        options: [
          { value: 'header', label: 'Authorization header (HTTP Basic — RFC 6749 preferred)' },
          { value: 'body', label: 'Request body (client_id / client_secret as form fields)' },
        ],
        dependsOn: { key: 'typeOptions.authKind', equals: 'oauth-client-credentials' },
        help:
          'How to send the client id/secret to the token endpoint.\n\n' +
          'The **header** form (RFC 6749 §2.3.1 preferred) is what most servers expect.\n\n' +
          'Switch to **body** when your server requires `client_id` / `client_secret` as form parameters.',
      },

      // ------- Body --------------------------------------------------------
      {
        kind: 'select',
        key: 'typeOptions.bodyKind',
        label: 'Body',
        options: [
          { value: 'none', label: 'No body' },
          { value: 'json', label: 'JSON' },
          { value: 'form-urlencoded', label: 'Form (application/x-www-form-urlencoded)' },
          { value: 'raw', label: 'Raw text' },
          { value: 'xml', label: 'XML' },
        ],
        help:
          'Request body format. The right `Content-Type` is set automatically (you can override it in **Headers** above).\n\n' +
          '`GET` / `HEAD` requests typically have no body — using one is allowed but uncommon.',
      },
      {
        kind: 'textarea',
        key: 'typeOptions.bodyRaw',
        label: 'JSON body',
        rows: 8,
        language: 'json',
        placeholder: '{ "name": "Alice", "email": "alice@example.com" }',
        dependsOn: { key: 'typeOptions.bodyKind', equals: 'json' },
        help:
          'JSON payload. We don\'t validate or pretty-print on save — you can keep it as you typed it.\n\n' +
          'Variables are expanded **after** stringification, so put `${env:NAME}` inside string values, not as bare tokens.\n\n' +
          VAR_SYNTAX_HINT,
      },
      {
        kind: 'kvList',
        key: 'typeOptions.bodyForm',
        label: 'Form fields',
        dependsOn: { key: 'typeOptions.bodyKind', equals: 'form-urlencoded' },
        help:
          '`application/x-www-form-urlencoded` body. Each row becomes one `key=value` pair, URL-encoded.\n\n' +
          'Toggle the checkbox to disable a row without removing it.\n\n' +
          VAR_SYNTAX_HINT,
      },
      {
        kind: 'textarea',
        key: 'typeOptions.bodyRaw',
        label: 'Raw body',
        rows: 8,
        placeholder: 'arbitrary text/plain payload',
        dependsOn: { key: 'typeOptions.bodyKind', equals: 'raw' },
        help: 'Body sent as text/plain (override Content-Type via Headers if needed). ' + VAR_SYNTAX_HINT,
      },
      {
        kind: 'textarea',
        key: 'typeOptions.bodyRaw',
        label: 'XML body',
        rows: 8,
        placeholder: '<?xml version="1.0"?><root>...</root>',
        dependsOn: { key: 'typeOptions.bodyKind', equals: 'xml' },
        help: 'Sent with Content-Type application/xml. ' + VAR_SYNTAX_HINT,
      },
      {
        kind: 'select',
        key: 'typeOptions.responseSink',
        label: 'Show response in',
        options: [
          { value: 'output', label: 'Run window only' },
          { value: 'panel', label: 'Run window + response panel' },
        ],
        help:
          'The raw response (status line, headers, body) always appears in the **Run** tool window.\n\n' +
          'Pick **Run window + response panel** to also show it in the **HTTP Response** tool window: status, time, size, headers and the body, with JSON as a collapsible tree. ' +
          'Useful for big JSON responses. Needs the plugin\'s "Run output" permission.',
      },
      // A script stored by the VS Code extension is kept but not run here: say so.
      {
        kind: 'textarea',
        key: 'typeOptions.assertScript',
        label: 'Assert script (not run)',
        rows: 4,
        readOnly: true,
        hideWhenEmpty: true,
        warning: ASSERT_NOTICE,
        help: ASSERT_NOTICE + ' The script stays in run.json untouched.',
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'number',
        key: 'typeOptions.timeoutMs',
        label: 'Timeout (ms)',
        min: 1,
        max: 600_000,
        help: 'Abort the request after this many milliseconds. Includes connect + response. Default 30_000.',
      },
      {
        kind: 'boolean',
        key: 'typeOptions.followRedirects',
        label: 'Follow redirects',
        inlineLabel: true,
        help: 'When enabled, 30x responses are followed up to 5 hops; the final response is what the run prints.',
      },
      {
        kind: 'select',
        key: 'typeOptions.proxyMode',
        label: 'Proxy',
        options: [
          { value: 'system', label: 'System (environment variables, ~/.curlrc)' },
          { value: 'none', label: 'No proxy' },
          { value: 'custom', label: 'Custom proxy' },
        ],
        help:
          'System: curl uses the proxy from http_proxy / https_proxy / ALL_PROXY (and NO_PROXY) of the IDE\'s environment or from ~/.curlrc. ' +
          'No proxy: always connect directly — use this when a request to a local or internal host fails with 502 / 503 from a proxy. ' +
          'Custom: send the request through the proxy below.',
      },
      {
        kind: 'text',
        key: 'typeOptions.proxyUrl',
        label: 'Proxy URL',
        placeholder: 'http://proxy.example.com:3128',
        dependsOn: { key: 'typeOptions.proxyMode', equals: 'custom' },
        help: 'http://, https:// or socks5:// with host and port. Credentials may be included (http://user:pass@host:port); in a run they are passed to curl through a file only you can read, not on its command line. ' + VAR_SYNTAX_HINT,
      },
      {
        kind: 'text',
        key: 'typeOptions.proxyBypass',
        label: 'Bypass proxy for',
        placeholder: 'localhost, 127.0.0.1, .internal.example.com',
        dependsOn: { key: 'typeOptions.proxyMode', equals: 'custom' },
        help: 'Hosts that connect directly, comma-separated. A leading dot matches the domain and its subdomains.',
      },
      {
        kind: 'boolean',
        key: 'typeOptions.verifyTls',
        label: 'Verify TLS certificate',
        inlineLabel: true,
        help: 'Disable for local servers with self-signed certs. Re-enable in production — turning this off accepts ANY certificate.',
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
    ],
  };
}
