package io.syntra.phone;

import java.io.IOException;

public final class ProtocolTest {
    public static void main(String[] args) throws Exception {
        try {
            new Link(args[0], false);
            throw new AssertionError("The Android client must reject loopback");
        } catch (IOException expected) {
            System.out.println("Loopback rejected in normal mode");
        }
        Link client = new Link(args[0], true);
        if (client.read().phase != 1) throw new AssertionError("No approval request");
        Thread.sleep(500);
        Link.Snapshot data = client.read();
        if (data.phase != 2 || data.at <= 0 || data.states.length != 1 || data.states[0] != 1 || data.providers[0] != 2 || data.aliases[0] != 19) throw new AssertionError("Bad summary");
        if (new Link(args[0], true).read().phase != 0) throw new AssertionError("Unexpected second phone");
    }
}
