// Trusted types (`base/browser/trustedTypes.js` of monaco-editor
// 0.58.0) and the `MonacoEnvironment` global (`Environment` in
// editor.api.d.ts): a host page may supply
// `MonacoEnvironment.createTrustedTypesPolicy`, and Monaco routes
// its policy creation through it, falling back to
// `window.trustedTypes.createPolicy`. A policy that throws is
// reported and treated as absent, as Monaco does.

const policies = new Map();

export function createTrustedTypesPolicy(policyName, policyOptions) {
  if (policies.has(policyName)) return policies.get(policyName);
  let policy;
  const environment = globalThis.MonacoEnvironment;
  try {
    policy = environment?.createTrustedTypesPolicy
      ? environment.createTrustedTypesPolicy(policyName, policyOptions)
      : globalThis.trustedTypes?.createPolicy(policyName, policyOptions);
  } catch (error) {
    setTimeout(() => { throw error; }, 0);
    policy = undefined;
  }
  policies.set(policyName, policy);
  return policy;
}

/** HTML through the named policy, or the string itself without one. */
export function trustedHtml(policyName, html) {
  const policy = createTrustedTypesPolicy(
    policyName, { createHTML: (value) => value });
  return policy?.createHTML ? policy.createHTML(html) : html;
}
