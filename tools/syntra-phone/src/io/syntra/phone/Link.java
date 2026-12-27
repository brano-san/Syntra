package io.syntra.phone;

import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.security.KeyStore;
import java.security.SecureRandom;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.util.Base64;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLParameters;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.TrustManagerFactory;

final class Link {
    private static final Pattern INVITE = Pattern.compile("syntra://pair/([0-9]{1,3}(?:[.][0-9]{1,3}){3}):([0-9]{1,5})/([a-zA-Z0-9_-]{80,1600})");
    private final InetSocketAddress endpoint;
    private final SSLContext context;
    private final X509Certificate certificate;
    private final byte[] token = new byte[33];

    Link(String invite, boolean test) throws Exception {
        Matcher fields = INVITE.matcher(invite);
        if (!fields.matches()) throw new IOException();
        InetAddress address = InetAddress.getByName(fields.group(1));
        if (!address.getHostAddress().equals(fields.group(1)) || !(address.isSiteLocalAddress() || test && address.isLoopbackAddress())) throw new IOException();
        endpoint = new InetSocketAddress(address, Integer.parseInt(fields.group(2)));
        if (endpoint.getPort() < 1024) throw new IOException();
        byte[] der = Base64.getUrlDecoder().decode(fields.group(3));
        certificate = (X509Certificate) CertificateFactory.getInstance("X.509").generateCertificate(new ByteArrayInputStream(der));
        certificate.checkValidity();
        certificate.verify(certificate.getPublicKey());
        KeyStore trust = KeyStore.getInstance(KeyStore.getDefaultType());
        trust.load(null, null);
        trust.setCertificateEntry("desktop", certificate);
        TrustManagerFactory managers = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm());
        managers.init(trust);
        context = SSLContext.getInstance("TLS");
        context.init(null, managers.getTrustManagers(), null);
        new SecureRandom().nextBytes(token);
        token[0] = 1;
    }

    static final class Snapshot {
        int phase;
        int code;
        long at;
        int[] states = new int[0];
        int[] providers = new int[0];
        long[] aliases = new long[0];
    }

    Snapshot read() throws IOException {
        try (Socket tcp = new Socket()) {
            tcp.connect(endpoint, 3000);
            tcp.setSoTimeout(3500);
            try (SSLSocket channel = (SSLSocket) context.getSocketFactory().createSocket(tcp, endpoint.getAddress().getHostAddress(), endpoint.getPort(), true)) {
                channel.setEnabledProtocols(new String[]{"TLSv1.3"});
                SSLParameters params = channel.getSSLParameters();
                params.setEndpointIdentificationAlgorithm("HTTPS");
                channel.setSSLParameters(params);
                channel.startHandshake();
                if (!certificate.equals(channel.getSession().getPeerCertificates()[0])) throw new IOException();
                channel.getOutputStream().write(token);
                channel.getOutputStream().flush();
                DataInputStream input = new DataInputStream(channel.getInputStream());
                Snapshot view = new Snapshot();
                view.phase = input.readUnsignedByte();
                if (view.phase == 1) view.code = input.readInt();
                if (view.phase != 2) return view;
                view.at = input.readLong();
                int count = input.readUnsignedByte();
                if (count > 24) throw new IOException();
                view.states = new int[count];
                view.providers = new int[count];
                view.aliases = new long[count];
                for (int i = 0; i < count; i++) {
                    view.states[i] = input.readUnsignedByte();
                    view.providers[i] = input.readUnsignedByte();
                    view.aliases[i] = input.readLong();
                    if (view.states[i] < 1 || view.states[i] > 4 || view.providers[i] < 1 || view.providers[i] > 2) throw new IOException();
                }
                return view;
            }
        }
    }
}
