package tools.twr.mobile.dev.pairing;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import java.net.ConnectException;
import java.net.SocketTimeoutException;
import java.security.cert.CertPathValidatorException;
import java.security.cert.CertificateException;
import javax.net.ssl.SSLHandshakeException;
import javax.net.ssl.SSLPeerUnverifiedException;
import org.junit.Test;

/** Certificate mode against a hub whose certificate the system doesn't trust: said in words. */
public class FailuresTest {
    @Test
    public void aSelfSignedHubIsAnUntrustedCertificate() {
        // What OkHttp throws for a twr gateway's own key on https://: the handshake failure
        // wrapping the certificate path one.
        SSLHandshakeException handshake = new SSLHandshakeException(
                "java.security.cert.CertPathValidatorException: Trust anchor for certification path not found.");
        handshake.initCause(new CertificateException(new CertPathValidatorException("Trust anchor for certification path not found.")));
        assertTrue(Failures.untrustedCertificate(handshake));
        // The message alone, as some providers give it.
        assertTrue(Failures.untrustedCertificate(new SSLHandshakeException(
                "java.security.cert.CertPathValidatorException: Trust anchor for certification path not found.")));
        // A certificate for another name.
        assertTrue(Failures.untrustedCertificate(new SSLPeerUnverifiedException("Hostname box not verified")));
    }

    @Test
    public void otherFailuresAreNot() {
        assertFalse(Failures.untrustedCertificate(new ConnectException("Connection refused")));
        assertFalse(Failures.untrustedCertificate(new SocketTimeoutException("timeout")));
        assertFalse(Failures.untrustedCertificate(new SSLHandshakeException("Connection reset")));
    }

    @Test
    public void theWordsNameNoException() {
        assertFalse(Failures.CERT_UNTRUSTED_TEXT.contains("Exception"));
        assertTrue(Failures.CERT_UNTRUSTED_TEXT.contains("without https://"));
    }
}
