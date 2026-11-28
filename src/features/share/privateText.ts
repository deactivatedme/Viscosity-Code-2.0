const credentialPattern =
  /\b(?:sk-[a-z0-9_-]{10,}|ghp_[a-z0-9_]{10,}|github_pat_[a-z0-9_]{10,}|AKIA[A-Z0-9]{16}|xox[baprs]-[a-z0-9-]{10,}|AIza[a-z0-9_-]{25,}|eyJ[a-z0-9_-]+\.[a-z0-9_-]+\.[a-z0-9_-]+)\b|\bBearer\s+[a-z0-9._~+/=-]+|\b[\w]*(?:KEY|TOKEN|SECRET|PASSWORD)\s*=\s*(?:"[^"]+"|'[^']+'|[^\s"';]+)/gi;

export function redactLikelySecrets(text: string) {
  let count = 0;
  const value = text.replace(credentialPattern, (match) => {
    count++;
    const prefix = match.match(/^(?:\bBearer\s+|\w+\s*=\s*)/i)?.[0] ?? "";
    return prefix + "[redacted]";
  });
  return { value, count };
}

export function checkSharedText(text: string) {
  if (
    redactLikelySecrets(text).count ||
    /(?:https?|file|wss?):\/\/|\bapi:[\w-]+|\b[A-Z]:[\\/]|(?:^|[\s"'(])(?:~?\/|\.\.?[\\/]|[\w.-]+[\\/])[\w.-]|\b[A-Z][A-Z0-9_]*(?:_API_KEY|_TOKEN|_SECRET|_PASSWORD)\b/i.test(
      text,
    )
  ) {
    throw Error(
      "Remove credentials, URL, environment, or path material before sharing.",
    );
  }
  return text;
}
