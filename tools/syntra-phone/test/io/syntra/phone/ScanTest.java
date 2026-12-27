package io.syntra.phone;

import com.google.zxing.BinaryBitmap;
import com.google.zxing.RGBLuminanceSource;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;

import java.awt.image.BufferedImage;
import java.io.File;
import javax.imageio.ImageIO;

public final class ScanTest {
    public static void main(String[] args) throws Exception {
        for (String file : args) {
            BufferedImage image = ImageIO.read(new File(file));
            int w = image.getWidth(), h = image.getHeight();
            int[] rgb = image.getRGB(0, 0, w, h, null, 0, w);
            RGBLuminanceSource source = new RGBLuminanceSource(w, h, rgb);
            String link = new QRCodeReader().decode(new BinaryBitmap(new HybridBinarizer(source))).getText();
            if (!link.equals("syntra://pair/192.168.4.42:49152/" + "a1bcDEfg-9".repeat(50))) throw new AssertionError("Unexpected QR code");
            System.out.println("Read pairing QR at " + w + " x " + h);
        }
    }
}
