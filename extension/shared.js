// URL pattern matching shared by the service worker and tests.
// Pattern syntax: `*` matches any run of characters, everything else is literal.
// A trailing `/*` also matches the bare origin, which Chrome may hand us
// without the final slash.
export function matchUrl(pattern, url) {
  const regex = toRegex(pattern);
  if (regex.test(url)) return true;
  if (pattern.endsWith("/*") && regex.test(`${url}/`)) return true;
  return false;
}

function toRegex(pattern) {
  const literal = pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`^${literal.replace(/\*/g, ".*")}$`);
}
