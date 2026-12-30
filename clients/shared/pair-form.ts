/**
 * What the pairing forms (mobile's Pair a hub, the desktop's Connect to another computer)
 * send, built from a scanned or pasted invitation or from a typed address and code.
 */
import type { PairRequest } from "./remote";
import {
  DEFAULT_PORT,
  displayCode,
  displayRoute,
  normalizeCode,
  parseAddress,
  parseRoute,
  type Invitation,
} from "./phone-pairing";
import { errorMessage } from "./errors";

/** Most characters of a hub name and a device name; a certificate-mode code's bounds. */
export const PAIR_LIMITS = { codeMin: 4, code: 128, name: 80 };

/** A typed hub address that names an HTTPS URL: certificate mode. Anything else is a
 * host or IP address for pinned, typed pairing. */
export function isCertificateAddress(address: string) {
  return /^[a-z][a-z0-9+.-]*:\/\//i.test(address.trim());
}

/** A name for the hub at an address: its host's first label ("workstation" for
 * `https://workstation.example:47321` or `workstation.local`), an IP address whole. */
export function hubNameFor(address: string): string {
  let host = "";
  const text = address.trim();
  if (isCertificateAddress(text)) {
    try {
      host = new URL(text).hostname.replace(/^\[|\]$/g, "");
    } catch {
      return "";
    }
  } else host = parseAddress(text)?.host || "";
  if (!host) return "";
  if (/^[\d.]+$/.test(host) || host.includes(":")) return host;
  return host.split(".")[0] || host;
}

/** The hub name an invitation suggests. */
export function invitationHubName(invitation: Invitation): string {
  if (invitation.version === 2) {
    if (invitation.name.trim()) return invitation.name.trim().slice(0, 80);
    const tls = invitation.routes.find((route) => route.startsWith("tls:"));
    return tls ? hubNameFor(displayRoute(tls)) : "twr hub";
  }
  return hubNameFor(invitation.url);
}

/** Where an invitation points, for its summary: a URL, or its routes. */
export function invitationAddresses(invitation: Invitation): string[] {
  if (invitation.version !== 2) return [invitation.url];
  return invitation.routes.filter((route) => {
    try {
      return parseRoute(route).kind === "tls";
    } catch {
      return false;
    }
  });
}

/** The code as the form shows it: `XXXX-XXXX-XXXX` for a twelve-character code. */
export function invitationCode(invitation: Invitation): string {
  return invitation.version === 2
    ? displayCode(invitation.code)
    : invitation.code;
}

export function requestFromInvitation(
  invitation: Invitation,
  names: { name: string; hubName: string },
): PairRequest {
  if (invitation.version === 2)
    return {
      pin: invitation.pin,
      gatewayId: invitation.id,
      routes: invitation.routes,
      ...(invitation.iroh ? { iroh: invitation.iroh } : {}),
      code: invitation.code,
      name: names.name.trim(),
      hubName: names.hubName.trim(),
    };
  return {
    url: invitation.url,
    code: invitation.code.trim(),
    name: names.name.trim(),
    hubName: names.hubName.trim(),
  };
}

/** What is wrong with a typed address and code, in words, or nothing. */
export function addressProblem(address: string, code: string) {
  const text = address.trim();
  if (isCertificateAddress(text)) {
    let url: URL | undefined;
    try {
      url = new URL(text);
    } catch {
      url = undefined;
    }
    if (!url || !/^https?:$/.test(url.protocol))
      return "The hub address isn't a web address. Enter it as the invitation shows it, such as https://workstation.example:47321.";
    const trimmed = code.trim();
    if (trimmed.length < PAIR_LIMITS.codeMin)
      return "The one-use code is too short.";
    if (trimmed.length > PAIR_LIMITS.code)
      return "The one-use code is too long.";
    return undefined;
  }
  if (!parseAddress(text))
    return "The hub address can't be used. Enter its name or IP address, with :port if it isn't 47321 (such as 192.168.1.20 or workstation.local:47321), or the https:// address of a hub with its own certificate.";
  if (!normalizeCode(code))
    return "The pairing code has 12 letters and digits, such as ABCD-EFGH-JK23. Check it on the hub.";
  return undefined;
}

/** A typed address and code: an `https://` URL pairs in certificate mode, anything else
 * by the typed pairing proof. Throws what is wrong, in words. */
export function requestFromAddress(
  address: string,
  code: string,
  names: { name: string; hubName: string },
): PairRequest {
  const problem = addressProblem(address, code);
  if (problem) throw new Error(problem);
  const base = { name: names.name.trim(), hubName: names.hubName.trim() };
  if (isCertificateAddress(address))
    return { ...base, url: address.trim(), code: code.trim() };
  return { ...base, address: address.trim(), code: normalizeCode(code)! };
}

/** The reject code the native layers give when certificate mode meets a certificate the
 * system doesn't trust (TwrTransportPlugin on Android and iOS). */
export const CERT_UNTRUSTED = "CERT_UNTRUSTED";

/** Whether `error` is certificate mode refusing the hub's certificate: the native code, or
 * the TLS stack's own words from a build that passes them through (Android's
 * `CertPathValidatorException: Trust anchor for certification path not found`, Node's
 * self-signed errors, iOS's `NSURLErrorServerCertificate…`). */
export function isUntrustedCertificate(error: unknown): boolean {
  if ((error as { code?: unknown } | null)?.code === CERT_UNTRUSTED)
    return true;
  return /CERT_UNTRUSTED|Trust anchor for certification path|CertPathValidatorException|self[- ]signed certificate|unable to verify the first certificate|DEPTH_ZERO_SELF_SIGNED_CERT|SELF_SIGNED_CERT_IN_CHAIN|ServerCertificate(?:Untrusted|HasUnknownRoot)|certificate for this server is invalid/i.test(
    errorMessage(error),
  );
}

/** The address to type instead of an `https://` one: its host, and `:port` unless 47321. */
export function pinnedAddressFor(address: string): string | undefined {
  if (!isCertificateAddress(address)) return undefined;
  let url: URL;
  try {
    url = new URL(address.trim());
  } catch {
    return undefined;
  }
  if (!url.hostname) return undefined;
  const port =
    url.port && url.port !== String(DEFAULT_PORT) ? `:${url.port}` : "";
  return `${url.hostname}${port}`;
}

/** Certificate mode against a hub whose certificate this device doesn't trust: most often
 * a hub twr set up itself, which pairs by its key, not by a certificate. */
export function untrustedCertificateText(address?: string): string {
  const typed = address && pinnedAddressFor(address);
  return `This hub's certificate isn't one this device trusts, so it can't pair by its https:// address. A hub twr set up itself pairs by its key: ${
    typed
      ? `enter ${typed} as the address (without https://)`
      : "enter its address without https://"
  }, or scan its QR code.`;
}

/** A pairing or connection error as the forms say it: machine tokens off, and the
 * three cases the contract names explained. `address`: the typed hub address, when the
 * error came from pairing with one. */
export function pairErrorText(error: unknown, address?: string): string {
  if (isUntrustedCertificate(error)) return untrustedCertificateText(address);
  const text = errorMessage(error);
  if (/PIN_MISMATCH/.test(text))
    return `${text.replace(/PIN_MISMATCH:\s*/g, "")} If the hub's key was reset (twr phone rekey), forget it here and pair again.`;
  return text.replace(/^(?:Error:\s*)?(?:BAD_CODE|UNREACHABLE):\s*/, "");
}

/** What a QR scan that finished after Android restored the app carries (Capacitor's
 * `appRestoredResult`): the scanned text, or undefined when the event is another plugin's,
 * a cancelled scan or a failed one. Android may stop the app while the camera is open; the
 * scan's result then reaches no waiting call, only this event. */
export function restoredScan(event: {
  pluginId?: string;
  methodName?: string;
  success?: boolean;
  data?: unknown;
}): string | undefined {
  if (
    event.pluginId !== "TwrTransport" ||
    event.methodName !== "scanInvitation" ||
    !event.success
  )
    return undefined;
  const invitation = (event.data as { invitation?: unknown } | undefined)
    ?.invitation;
  return typeof invitation === "string" && invitation ? invitation : undefined;
}
