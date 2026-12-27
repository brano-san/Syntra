package io.syntra.phone;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.Typeface;
import android.hardware.Camera;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import com.google.zxing.BinaryBitmap;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;

import java.text.DateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

@SuppressWarnings("deprecation")
public final class Main extends Activity {
    private static final int PAPER = 0xff191919, TITLE = 0xfff2f2ef, META = 0xffb5b5b2, ACCENT = 0xffffac7d;
    private final Handler ui = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final boolean ru = Locale.getDefault().getLanguage().equals("ru");
    private Camera camera;
    private Link link;
    private int generation;
    private boolean foreground;
    private LinearLayout items;
    private TextView status;
    private Link.Snapshot displayed;
    private long received;
    private long lastTry;
    private final Runnable clock = this::refreshAge;

    private String t(String en, String russian) { return ru ? russian : en; }
    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }

    private TextView text(LinearLayout parent, String label, int size, int color) {
        TextView view = new TextView(this);
        view.setText(label);
        view.setTextSize(size);
        view.setTextColor(color);
        view.setPadding(0, dp(7), 0, dp(7));
        parent.addView(view);
        return view;
    }

    private void button(LinearLayout parent, String label, View.OnClickListener action) {
        Button view = new Button(this);
        view.setText(label);
        view.setAllCaps(false);
        view.setTextColor(ACCENT);
        view.setOnClickListener(action);
        parent.addView(view, -1, dp(56));
    }

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(PAPER);
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            v.setPadding(dp(22), dp(18) + insets.getSystemWindowInsetTop(), dp(22), dp(14) + insets.getSystemWindowInsetBottom());
            return insets;
        });
        text(root, "Syntra", 30, TITLE).setTypeface(Typeface.DEFAULT_BOLD);
        status = text(root, "", 15, META);
        ScrollView scroll = new ScrollView(this);
        items = new LinearLayout(this);
        items.setOrientation(LinearLayout.VERTICAL);
        scroll.addView(items);
        root.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        button(root, t("Scan desktop QR code", "Сканировать QR-код на ПК"), v -> {
            if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) scan();
            else requestPermissions(new String[]{Manifest.permission.CAMERA}, 7);
        });
        button(root, t("Disconnect", "Отключиться"), v -> reset());
        setContentView(root);
        reset();
    }

    private void reset() {
        generation++;
        releaseCamera();
        ui.removeCallbacksAndMessages(null);
        link = null;
        displayed = null;
        items.removeAllViews();
        status.setTextColor(META);
        status.setText(t("Read-only   /   Local network", "Только чтение   /   Локальная сеть"));
        text(items, t("Open Settings → General → Phone summary in Syntra on your computer. Choose your local network and scan the code.", "На ПК откройте Настройки → Общие → Сводка на телефоне. Выберите локальную сеть и отсканируйте код."), 19, TITLE);
        text(items, t("Compare the numbers before granting access. Revoke access on your computer to pair a different phone.", "Перед подключением сверьте цифры. Чтобы подключить другой телефон, сначала отзовите доступ на ПК."), 15, META);
    }

    @Override public void onRequestPermissionsResult(int code, String[] names, int[] result) {
        super.onRequestPermissionsResult(code, names, result);
        if (code != 7) return;
        if (result.length > 0 && result[0] == PackageManager.PERMISSION_GRANTED) ui.post(this::scan);
        else status.setText(t("Camera permission required to scan", "Для сканирования нужен доступ к камере"));
    }

    private void scan() {
        reset();
        items.removeAllViews();
        status.setText(t("Fit the full QR code in the frame", "Поместите весь QR-код в кадр"));
        SurfaceView preview = new SurfaceView(this);
        preview.getHolder().addCallback(new SurfaceHolder.Callback() {
            @Override public void surfaceCreated(SurfaceHolder holder) { }
            @Override public void surfaceDestroyed(SurfaceHolder holder) { releaseCamera(); }
            @Override public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {
                if (!foreground || !holder.getSurface().isValid()) return;
                releaseCamera();
                try {
                    camera = Camera.open();
                    Camera.Parameters p = camera.getParameters();
                    if (p.getSupportedFocusModes().contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE))
                        p.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE);
                    Camera.Size selected = null;
                    for (Camera.Size s : p.getSupportedPreviewSizes()) {
                        if (s.width <= 1600 && s.height <= 1200 && (selected == null || s.height > selected.height)) selected = s;
                    }
                    if (selected != null) p.setPreviewSize(selected.width, selected.height);
                    camera.setParameters(p);
                    int rotation = getWindowManager().getDefaultDisplay().getRotation();
                    Camera.CameraInfo info = new Camera.CameraInfo();
                    Camera.getCameraInfo(0, info);
                    camera.setDisplayOrientation((info.orientation - 90 * rotation + 360) % 360);
                    camera.setPreviewDisplay(holder);
                    camera.startPreview();
                    camera.setOneShotPreviewCallback(Main.this::decode);
                } catch (Exception e) {
                    releaseCamera();
                    status.setText(t("Camera unavailable", "Камера недоступна"));
                }
            }
        });
        items.addView(preview, -1, Math.max(dp(240), getResources().getDisplayMetrics().widthPixels - dp(44)));
    }

    private void decode(byte[] data, Camera source) {
        if (source != camera || data == null) return;
        Camera.Size size = source.getParameters().getPreviewSize();
        int epoch = generation;
        worker.execute(() -> {
            try {
                PlanarYUVLuminanceSource frame = new PlanarYUVLuminanceSource(data, size.width, size.height, 0, 0, size.width, size.height, false);
                String invite = new QRCodeReader().decode(new BinaryBitmap(new HybridBinarizer(frame))).getText();
                Link next = new Link(invite, false);
                ui.post(() -> {
                    if (epoch != generation || camera != source) return;
                    releaseCamera();
                    items.removeAllViews();
                    link = next;
                    status.setText(t("Connecting…", "Подключение…"));
                    poll();
                });
            } catch (Exception e) {
                ui.postDelayed(() -> {
                    if (camera == source && epoch == generation) source.setOneShotPreviewCallback(this::decode);
                }, 180);
            }
        });
    }

    private void releaseCamera() {
        if (camera == null) return;
        Camera current = camera;
        camera = null;
        current.release();
    }

    private void poll() {
        if (link == null || !foreground) return;
        Link current = link;
        int epoch = generation;
        lastTry = SystemClock.elapsedRealtime();
        worker.execute(() -> {
            try {
                Link.Snapshot data = current.read();
                ui.post(() -> {
                    if (generation != epoch || !foreground) return;
                    if (data.phase == 0) {
                        reset();
                        status.setText(t("Access denied", "В доступе отказано"));
                        return;
                    }
                    show(data);
                    ui.postDelayed(this::poll, data.phase == 1 ? 1200 : 3000);
                });
            } catch (Exception error) {
                ui.post(() -> {
                    if (generation != epoch || !foreground) return;
                    offline();
                    ui.postDelayed(this::poll, 5000);
                });
            }
        });
    }

    private void offline() {
        status.setTextColor(ACCENT);
        status.setText(t("Offline · Snapshot is out of date", "Нет связи · Сводка устарела"));
        ui.removeCallbacks(clock);
        if (displayed == null) items.removeAllViews();
    }

    private void refreshAge() {
        if (displayed == null) return;
        long age = (SystemClock.elapsedRealtime() - received) / 1000;
        if (age >= 7) { offline(); return; }
        String time = DateFormat.getTimeInstance(DateFormat.MEDIUM).format(new Date(displayed.at));
        status.setText(t("Online", "На связи") + " · " + time + " · " + age + t("s ago", " с назад"));
        ui.postDelayed(clock, 1000);
    }

    private void show(Link.Snapshot data) {
        ui.removeCallbacks(clock);
        if (data.phase == 3 || SystemClock.elapsedRealtime() - lastTry > 6500) { offline(); return; }
        status.setTextColor(META);
        items.removeAllViews();
        if (data.phase == 1) {
            status.setText(t("Waiting for desktop confirmation", "Ожидаем подтверждения на ПК"));
            text(items, String.format(Locale.ROOT, "%04d %04d", data.code / 10000, data.code % 10000), 38, ACCENT).setGravity(Gravity.CENTER);
            text(items, t("Allow viewing on the PC only if the codes match.", "Разрешите просмотр на ПК, только если коды совпадают."), 17, TITLE);
            return;
        }
        displayed = data;
        received = SystemClock.elapsedRealtime() - Math.max(0, Math.min(5000, System.currentTimeMillis() - data.at));
        refreshAge();
        String[] names = ru ? new String[]{"", "Нужен ответ", "В работе", "Ошибка", "Готово"} : new String[]{"", "Needs a reply", "Running", "Failed", "Done"};
        int[] colors = {TITLE, 0xffffc45c, 0xff85bfff, 0xffff8181, 0xff8adbaa};
        if (data.states.length == 0) text(items, t("No active tasks", "Нет активных задач"), 20, TITLE);
        for (int i = 0; i < data.states.length; i++) {
            int state = data.states[i];
            String provider = data.providers[i] == 1 ? "Claude" : "Codex";
            TextView title = text(items, provider + String.format(Locale.ROOT,"   #%06X",data.aliases[i] & 0xffffffL), 17, TITLE);
            title.setPadding(0,dp(18),0,0);
            text(items, names[state], 16, colors[state]);
        }
    }

    @Override public void onResume() {
        super.onResume();
        foreground = true;
        if (link != null) { offline(); poll(); }
    }

    @Override public void onPause() {
        foreground = false;
        generation++;
        ui.removeCallbacksAndMessages(null);
        if (camera != null) reset();
        if (link != null) offline();
        super.onPause();
    }

    @Override public void onDestroy() {
        worker.shutdownNow();
        super.onDestroy();
    }
}
