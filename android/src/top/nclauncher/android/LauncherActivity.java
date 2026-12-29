package top.nclauncher.android;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.CompoundButton;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.Switch;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.FileReader;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLEncoder;
import java.nio.charset.Charset;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Enumeration;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * Fast native NCLR launcher screen for Android.
 *
 * <p>The launcher is a normal Android Activity: it appears immediately and
 * only starts the native game Activity (the Rust/Horizon engine) when the
 * player taps "启动游戏". Accounts and the resource center are handled here
 * with plain Android views and background threads.</p>
 */
public class LauncherActivity extends Activity {
    private static final int PAGE_MAIN = 0;
    private static final int PAGE_ACCOUNT = 1;
    private static final int PAGE_RESOURCES = 2;
    private static final int PAGE_VERSIONS = 3;
    private static final int PAGE_TOUCH = 4;
    private static final int PAGE_SETTINGS = 5;
    private static final int REQ_JAVA_JAR = 3057;

    private static final String NCLR_API = "https://nclauncher.top/api/v1";
    private static final String NCLR_SITE = "https://nclauncher.top";
    private static final String MODRINTH_API = "https://api.modrinth.com/v2";
    private static final String UA = "NCLR-Android/0.3 (https://nclauncher.top; Android port of NCLR)";

    private static final int COL_BG_TOP = 0xFF0A0F16;
    private static final int COL_BG_BOTTOM = 0xFF121B24;
    private static final int COL_CARD = 0xCC141C26;
    private static final int COL_CARD_STROKE = 0x33FFFFFF;
    private static final int COL_ACCENT = 0xFF8CFFC7;
    private static final int COL_ACCENT_DARK = 0xFF6BE0AB;
    private static final int COL_BTN = 0x991A2430;
    private static final int COL_BTN_STROKE = 0x33FFFFFF;
    private static final int COL_TEXT = 0xFFF2F7F8;
    private static final int COL_DIM = 0xFFA8B7C4;
    private static final int COL_WARN = 0xFFFFB86B;
    private static final int COL_ERR = 0xFFFF7B7B;

    private final Handler ui = new Handler(Looper.getMainLooper());
    private final ExecutorService pool = Executors.newCachedThreadPool();
    private final java.util.Set<String> autoConverting = java.util.Collections.synchronizedSet(new java.util.HashSet<String>());
    
    private File gameDir;
    private SharedPreferences prefs;
    private int currentPage = PAGE_MAIN;
    private int currentNav = 0;
    private boolean introShowing = false;
    private boolean launching = false;
    private View launchSplash = null;
    private Bitmap homeBgBitmap = null;

    // account page state
    private volatile boolean loginCancelled = false;
    private volatile boolean loginRunning = false;
    private TextView loginStatusView;
    private TextView loginCodeView;
    private TextView loginUriView;

    // resource page state
    private String resKind = "mods";
    private List<ResourceItem> resItems = new ArrayList<ResourceItem>();
    private ResourceItem openItem = null;
    private ScrollView resScroll;
    private LinearLayout resContent;
    private TextView resStatusView;
    private Button resRefreshButton;
    private String resStatusText = "";

    // ------------------------------------------------------------------
    // Activity lifecycle
    // ------------------------------------------------------------------

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().setFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN,
                WindowManager.LayoutParams.FLAG_FULLSCREEN);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        gameDir = new File(getFilesDir(), "horizon/game");
        if (!gameDir.exists()) gameDir.mkdirs();
        prefs = getSharedPreferences("nclr_launcher", MODE_PRIVATE);
        applyGraphicsApi(prefs.getString("graphics_api", "opengl"), false);
        String autoConvert = getIntent() == null ? null : getIntent().getStringExtra("convert_jar");
        boolean showIntro = savedInstanceState == null
                && (autoConvert == null || autoConvert.isEmpty())
                && prefs.getBoolean("launch_intro", false);
        if (showIntro) {
            introShowing = true;
            setContentView(buildIntroView());
            ui.postDelayed(new Runnable() {
                @Override public void run() {
                    if (isFinishing() || isDestroyed()) return;
                    introShowing = false;
                    showMain();
                }
            }, 950);
        } else if (autoConvert != null && !autoConvert.isEmpty()) {
            importJavaJar(new File(autoConvert), true);
        } else {
            showMain();
        }
        scanModInbox();
    }

    @Override
    public void setContentView(View view) {
        super.setContentView(view);
        installPressAnimations(view);
        if (prefs != null && view != null && prefs.getBoolean("page_motion", false)) {
            view.setAlpha(0f);
            view.animate().alpha(1f).setDuration(180).start();
        }
    }

    /** Adds a small springy press feedback to every clickable control and card. */
    private void installPressAnimations(View view) {
        if (view == null) return;
        Object existingTag = view.getTag();
        if ("nclr_no_press".equals(existingTag)) return;
        if (view instanceof EditText || view instanceof SeekBar || view instanceof Switch) return;
        if (view.isClickable() && !(view instanceof ScrollView) && !"nclr_press".equals(existingTag)) {
            view.setTag("nclr_press");
            view.setOnTouchListener(new View.OnTouchListener() {
                @Override public boolean onTouch(final View v, MotionEvent event) {
                    int action = event.getActionMasked();
                    if (action == MotionEvent.ACTION_DOWN) {
                        v.animate().cancel();
                        v.animate().scaleX(0.955f).scaleY(0.955f).alpha(0.82f)
                                .setDuration(90).start();
                    } else if (action == MotionEvent.ACTION_UP
                            || action == MotionEvent.ACTION_CANCEL) {
                        v.animate().cancel();
                        v.animate().scaleX(1f).scaleY(1f).alpha(1f)
                                .setDuration(150).start();
                    }
                    return false;
                }
            });
        }
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) {
                installPressAnimations(group.getChildAt(i));
            }
        }
    }

    private View buildIntroView() {
        FrameLayout root = new FrameLayout(this);
        root.setBackground(bgGradient(COL_BG_TOP, COL_BG_BOTTOM, 0f));
        LinearLayout center = new LinearLayout(this);
        center.setOrientation(LinearLayout.VERTICAL);
        center.setGravity(Gravity.CENTER);
        ImageView icon = new ImageView(this);
        Bitmap brand = assetBitmap("ui/brand_icon_dark.png");
        if (brand != null) icon.setImageBitmap(brand);
        icon.setScaleType(ImageView.ScaleType.FIT_CENTER);
        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(dp(76), dp(76));
        ilp.gravity = Gravity.CENTER_HORIZONTAL;
        ilp.bottomMargin = dp(14);
        center.addView(icon, ilp);
        TextView title = textView("NCLR", 46f, 0xFFFFFFFF, true);
        title.setGravity(Gravity.CENTER);
        TextView sub = textView("Native Craft Launcher Rust", 14f, COL_ACCENT, false);
        sub.setGravity(Gravity.CENTER);
        center.addView(title);
        center.addView(sub);
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER);
        root.addView(center, lp);
        return root;
    }

    @Override
    protected void onResume() {
        super.onResume();
        launching = false;
        if (launchSplash != null) {
            ViewGroup parent = launchSplash.getParent() instanceof ViewGroup
                    ? (ViewGroup) launchSplash.getParent() : null;
            if (parent != null) parent.removeView(launchSplash);
            launchSplash = null;
        }
        if (!introShowing && currentPage == PAGE_MAIN) {
            showMain();
        }
        scanModInbox();
    }

    @Override
    public void onBackPressed() {
        if (currentPage == PAGE_RESOURCES && openItem != null) {
            openItem = null;
            resStatusText = "";
            renderResourceList();
        } else if (currentPage != PAGE_MAIN) {
            cancelLogin();
            showMain();
        } else {
            super.onBackPressed();
        }
    }

    @Override
    protected void onDestroy() {
        loginCancelled = true;
        pool.shutdownNow();
        super.onDestroy();
    }

    private void hideSystemUi() {
        View decor = getWindow().getDecorView();
        decor.setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                | View.SYSTEM_UI_FLAG_FULLSCREEN
                | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_STABLE);
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private GradientDrawable bg(int color, float radiusDp) {
        GradientDrawable g = new GradientDrawable();
        g.setShape(GradientDrawable.RECTANGLE);
        g.setColor(color);
        g.setCornerRadius((float) Math.round(radiusDp * getResources().getDisplayMetrics().density));
        return g;
    }

    private GradientDrawable bgStroke(int color, float radiusDp, int strokeColor, float strokeDp) {
        GradientDrawable g = bg(color, radiusDp);
        g.setStroke(Math.max(1, dp((int) strokeDp)), strokeColor);
        return g;
    }

    private GradientDrawable bgGradient(int top, int bottom, float radiusDp) {
        GradientDrawable g = new GradientDrawable(
                GradientDrawable.Orientation.TL_BR, new int[]{top, bottom});
        g.setShape(GradientDrawable.RECTANGLE);
        g.setCornerRadius((float) Math.round(radiusDp * getResources().getDisplayMetrics().density));
        return g;
    }

    private TextView textView(String text, float sp, int color, boolean bold) {
        TextView t = new TextView(this);
        t.setText(text);
        t.setTextSize(sp);
        t.setTextColor(color);
        if (bold) t.setTypeface(Typeface.DEFAULT_BOLD);
        t.setLineSpacing(0f, 1.15f);
        return t;
    }

    private TextView heading(String text) {
        TextView t = textView(text, 20f, COL_TEXT, true);
        return t;
    }

    private TextView label(String text) {
        TextView t = textView(text, 12f, COL_DIM, true);
        t.setLetterSpacing(0.08f);
        return t;
    }

    private Button button(String text, int fill, int textColor, int heightDp, View.OnClickListener l) {
        Button b = new Button(this);
        b.setText(text);
        b.setTextSize(16f);
        b.setTextColor(textColor);
        b.setTypeface(Typeface.DEFAULT_BOLD);
        b.setAllCaps(false);
        b.setGravity(Gravity.CENTER);
        b.setPadding(dp(14), 0, dp(14), 0);
        b.setMinHeight(0);
        b.setMinimumHeight(0);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        b.setStateListAnimator(null);
        b.setBackground(bgStroke(fill, 8f, COL_BTN_STROKE, 1f));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(heightDp));
        b.setLayoutParams(lp);
        b.setOnClickListener(l);
        return b;
    }

    private Button accentButton(String text, int heightDp, View.OnClickListener l) {
        Button b = button(text, COL_ACCENT, 0xFF06251A, heightDp, l);
        b.setBackground(bgGradient(0xFF9BFFD0, 0xFF78E8B6, 12f));
        return b;
    }

    private Button smallButton(String text, int heightDp, View.OnClickListener l) {
        Button b = button(text, COL_BTN, COL_TEXT, heightDp, l);
        b.setTextSize(14f);
        return b;
    }

    private LinearLayout.LayoutParams lp(int w, int h) {
        return new LinearLayout.LayoutParams(w, h);
    }

    private LinearLayout.LayoutParams lpMatch(int h) {
        return new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, h < 0 ? ViewGroup.LayoutParams.WRAP_CONTENT : dp(h));
    }

    private LinearLayout.LayoutParams lpWeight(float weight) {
        return new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, weight);
    }

    private LinearLayout card() {
        LinearLayout c = new LinearLayout(this);
        c.setOrientation(LinearLayout.VERTICAL);
        c.setPadding(dp(16), dp(14), dp(16), dp(14));
        c.setBackground(bgStroke(COL_CARD, 12f, COL_CARD_STROKE, 1f));
        return c;
    }

    private View rootBackground() {
        FrameLayout root = new FrameLayout(this);
        root.setBackground(bgGradient(COL_BG_TOP, COL_BG_BOTTOM, 0f));
        return root;
    }

    // ------------------------------------------------------------------
    // Official NCLR sidebar / glass shell (ported from ios/NCLRSidebar.swift
    // and ios/NCLRLauncherPageContent.swift in NativeCraftLauncherRust/NCLR)
    // ------------------------------------------------------------------

    private Bitmap assetBitmap(String path) {
        try {
            InputStream in = getAssets().open(path);
            try {
                return BitmapFactory.decodeStream(in);
            } finally {
                in.close();
            }
        } catch (Exception e) {
            return null;
        }
    }

    private ImageView assetImage(String path, int wDp, int hDp, float cornerDp) {
        ImageView iv = new ImageView(this);
        iv.setScaleType(ImageView.ScaleType.FIT_CENTER);
        Bitmap bmp = assetBitmap(path);
        if (bmp != null) {
            if (cornerDp > 0f) {
                int bw = bmp.getWidth();
                int bh = bmp.getHeight();
                Bitmap rounded = Bitmap.createBitmap(bw, bh, Bitmap.Config.ARGB_8888);
                Canvas canvas = new Canvas(rounded);
                Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
                paint.setShader(new BitmapShader(bmp, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP));
                float radius = cornerDp * getResources().getDisplayMetrics().density;
                canvas.drawRoundRect(new RectF(0, 0, bw, bh), radius, radius, paint);
                iv.setImageBitmap(rounded);
            } else {
                iv.setImageBitmap(bmp);
            }
        }
        if (wDp > 0 && hDp > 0) {
            iv.setLayoutParams(new LinearLayout.LayoutParams(dp(wDp), dp(hDp)));
        }
        return iv;
    }

    private ImageView iconView(int resId, int sizeDp, int tint) {
        ImageView iv = new ImageView(this);
        iv.setImageResource(resId);
        iv.setColorFilter(tint);
        iv.setScaleType(ImageView.ScaleType.FIT_CENTER);
        return iv;
    }

    private GradientDrawable glassBg(boolean selected) {
        if (selected) return bgStroke(0x2E8CFFC7, 11f, 0x668CFFC7, 1f);
        return bg(NONE_COLOR, 11f);
    }
    private static final int NONE_COLOR = 0x00000000;

    private LinearLayout buildSidebar(int navIndex) {
        LinearLayout side = new LinearLayout(this);
        side.setOrientation(LinearLayout.VERTICAL);
        side.setPadding(dp(10), dp(14), dp(10), dp(12));
        side.setBackground(bgStroke(0xA60A111C, 26f, 0x24FFFFFF, 1f));

        LinearLayout brand = new LinearLayout(this);
        brand.setOrientation(LinearLayout.HORIZONTAL);
        brand.setGravity(Gravity.CENTER_VERTICAL);
        brand.setPadding(dp(4), dp(2), dp(4), dp(10));
        ImageView logo = assetImage("ui/brand_icon_dark.png", 34, 34, 9f);
        brand.addView(logo);
        LinearLayout brandText = new LinearLayout(this);
        brandText.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams btl = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        btl.leftMargin = dp(9);
        brandText.addView(textView("NCLR", 21f, COL_TEXT, true));
        TextView launchTag = textView("LAUNCHER", 8f, COL_ACCENT, true);
        launchTag.setLetterSpacing(0.22f);
        brandText.addView(launchTag);
        brand.addView(brandText, btl);
        side.addView(brand, lpMatch(-1));

        ScrollView navScroll = new ScrollView(this);
        navScroll.setVerticalScrollBarEnabled(false);
        LinearLayout navList = new LinearLayout(this);
        navList.setOrientation(LinearLayout.VERTICAL);
        navScroll.addView(navList, new ScrollView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        side.addView(navScroll, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        final String[] titles = {"游戏", "实例", "模组", "光影", "资源包", "下载", "触控", "设置"};
        final int[] icons = {
                R.drawable.ic_nav_game, R.drawable.ic_nav_instances, R.drawable.ic_nav_box,
                R.drawable.ic_nav_sun, R.drawable.ic_nav_grid, R.drawable.ic_nav_download,
                R.drawable.ic_nav_touch, R.drawable.ic_nav_settings
        };
        for (int i = 0; i < titles.length; i++) {
            final int idx = i;
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(dp(10), 0, dp(8), 0);
            row.setBackground(bgStroke(idx == navIndex ? 0x33FFFFFF : 0x00000000, 14f,
                    idx == navIndex ? 0x26FFFFFF : 0x00000000, 1f));
            int tint = idx == navIndex ? 0xFFFFFFFF : 0xCCD6E2E8;
            row.addView(iconView(icons[i], 24, tint), new LinearLayout.LayoutParams(dp(26), dp(46)));
            TextView title = textView(titles[i], 14.5f, idx == navIndex ? 0xFFFFFFFF : 0xCCD6E2E8,
                    idx == navIndex);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            tlp.leftMargin = dp(10);
            row.addView(title, tlp);
            row.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (idx == 0) showMain();
                    else if (idx == 1) showVersions();
                    else if (idx == 2) showResources("mods");
                    else if (idx == 3) showResources("shaders");
                    else if (idx == 4) showResources("packs");
                    else if (idx == 5) showDownloads();
                    else if (idx == 6) showTouchPage();
                    else showSettingsPage();
                }
            });
            LinearLayout.LayoutParams rlp = lpMatch(46);
            rlp.topMargin = dp(3);
            navList.addView(row, rlp);
        }


        JSONObject store = loadStore();
        String name = activeName(store);
        String kind = activeKind(store);
        String shownName = name.isEmpty() ? "未登录" : name;
        String detail = "microsoft".equals(kind) ? "Microsoft 账号" : (name.isEmpty() ? "Microsoft 账号" : "离线模式");
        LinearLayout acc = new LinearLayout(this);
        acc.setOrientation(LinearLayout.HORIZONTAL);
        acc.setGravity(Gravity.CENTER_VERTICAL);
        acc.setPadding(dp(8), dp(6), dp(6), dp(6));
        acc.setBackground(bgStroke(navIndex == 8 ? 0x2E8CFFC7 : 0x00000000, 11f,
                navIndex == 8 ? 0x668CFFC7 : 0x00000000, 1f));
        TextView avatar = textView(name.isEmpty() ? "N" : name.substring(0, 1).toUpperCase(Locale.ROOT),
                15f, COL_ACCENT, true);
        avatar.setGravity(Gravity.CENTER);
        avatar.setBackground(bgStroke(0x298CFFC7, 9f, 0x00000000, 0f));
        acc.addView(avatar, new LinearLayout.LayoutParams(dp(32), dp(32)));
        LinearLayout accText = new LinearLayout(this);
        accText.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams atl = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        atl.leftMargin = dp(9);
        TextView an = textView(shownName, 13f, COL_TEXT, true);
        an.setSingleLine(true);
        accText.addView(an);
        TextView ad = textView(detail, 10f, COL_DIM, false);
        ad.setSingleLine(true);
        accText.addView(ad);
        acc.addView(accText, atl);
        acc.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { showAccount(); }
        });
        side.addView(acc, lpMatch(52));
        return side;
    }

    private FrameLayout shell(int navIndex) {
        FrameLayout root = new FrameLayout(this);
        root.setBackground(bgGradient(COL_BG_TOP, COL_BG_BOTTOM, 0f));
        LinearLayout side = buildSidebar(navIndex);
        FrameLayout.LayoutParams slp = new FrameLayout.LayoutParams(dp(138),
                ViewGroup.LayoutParams.MATCH_PARENT);
        slp.leftMargin = dp(10);
        slp.topMargin = dp(10);
        slp.bottomMargin = dp(10);
        root.addView(side, slp);
        return root;
    }

    private FrameLayout.LayoutParams shellContentLp() {
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        lp.leftMargin = dp(158);
        return lp;
    }
    // ------------------------------------------------------------------
    // Account store (matches nclr-accounts.json read by the Rust engine)
    // ------------------------------------------------------------------

    private File storeFile() {
        return new File(gameDir, "nclr-accounts.json");
    }

    private JSONObject loadStore() {
        try {
            File f = storeFile();
            if (!f.isFile()) return new JSONObject();
            byte[] data = readAll(new java.io.FileInputStream(f));
            String text = new String(data, Charset.forName("UTF-8")).trim();
            if (text.isEmpty()) return new JSONObject();
            return new JSONObject(text);
        } catch (Exception e) {
            return new JSONObject();
        }
    }

    private void saveStore(JSONObject store) throws Exception {
        if (!gameDir.exists()) gameDir.mkdirs();
        File tmp = new File(gameDir, "nclr-accounts.tmp");
        File dst = storeFile();
        byte[] bytes = store.toString().getBytes(Charset.forName("UTF-8"));
        FileOutputStream out = new FileOutputStream(tmp);
        try {
            out.write(bytes);
            out.flush();
        } finally {
            out.close();
        }
        if (!tmp.renameTo(dst)) {
            // Fall back to overwriting directly.
            FileOutputStream o2 = new FileOutputStream(dst);
            try {
                o2.write(bytes);
                o2.flush();
            } finally {
                o2.close();
            }
            tmp.delete();
        }
    }

    private String activeName(JSONObject store) {
        JSONObject a = store.optJSONObject("active");
        if (a == null) return "";
        return str(a, "name");
    }

    private String activeKind(JSONObject store) {
        JSONObject a = store.optJSONObject("active");
        if (a == null) return "";
        return str(a, "kind");
    }

    private String clientIdFromEnv() {
        try {
            File f = new File(getFilesDir(), "horizon-android.env");
            if (!f.isFile()) return "";
            String text = new String(readAll(new java.io.FileInputStream(f)), Charset.forName("UTF-8"));
            for (String line : text.split("\r?\n")) {
                String s = line.trim();
                if (s.startsWith("HORIZON_MSA_CLIENT_ID=")) {
                    return s.substring("HORIZON_MSA_CLIENT_ID=".length()).trim();
                }
            }
        } catch (Exception ignored) {
        }
        return "";
    }

    // ------------------------------------------------------------------
    // Main page
    // ------------------------------------------------------------------

    private void showMain() {
        currentPage = PAGE_MAIN;
        currentNav = 0;
        openItem = null;
        hideSystemUi();

        FrameLayout root = new FrameLayout(this);
        root.setBackground(bgGradient(COL_BG_TOP, COL_BG_BOTTOM, 0f));

        // Full-screen official-style Minecraft panorama backdrop (clean plate
        // derived from the original NCLR home composition).
        ImageView hero = assetImage("ui/home_bg.jpg", 0, 0, 0f);
        hero.setScaleType(ImageView.ScaleType.CENTER_CROP);
        root.addView(hero, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Standing 3D player model driven by the active account's own skin
        // (Minecraft username/uuid -> Crafatar render, cached locally).
        addAccountSkinModel(root);

        LinearLayout side = buildSidebar(0);
        FrameLayout.LayoutParams slp = new FrameLayout.LayoutParams(dp(138),
                ViewGroup.LayoutParams.MATCH_PARENT);
        slp.leftMargin = dp(10);
        slp.topMargin = dp(10);
        slp.bottomMargin = dp(10);
        root.addView(side, slp);

        FrameLayout content = new FrameLayout(this);
        root.addView(content, shellContentLp());

        final int modCount = countFiles(new File(gameDir, "horizon-mods"), ".hmod");
        final int shaderCount = countPacks(new File(gameDir, "shaderpacks"));
        final int packCount = countPacks(new File(gameDir, "resourcepacks"));

        // Official home top-right 2x2 glass stats.
        LinearLayout statsWrap = new LinearLayout(this);
        statsWrap.setOrientation(LinearLayout.VERTICAL);
        statsWrap.setGravity(Gravity.RIGHT);
        FrameLayout.LayoutParams swlp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        swlp.gravity = Gravity.TOP | Gravity.RIGHT;
        swlp.topMargin = dp(14);
        swlp.rightMargin = dp(16);
        content.addView(statsWrap, swlp);

        LinearLayout row1 = new LinearLayout(this);
        row1.setOrientation(LinearLayout.HORIZONTAL);
        row1.addView(statCard("已启用模组", modCount, R.drawable.ic_nav_puzzle, new View.OnClickListener() {
            @Override public void onClick(View v) { showResources("mods"); }
        }));
        row1.addView(statCard("游戏实例", 1, R.drawable.ic_nav_instances, new View.OnClickListener() {
            @Override public void onClick(View v) { showVersions(); }
        }));
        statsWrap.addView(row1);
        LinearLayout row2 = new LinearLayout(this);
        row2.setOrientation(LinearLayout.HORIZONTAL);
        row2.addView(statCard("光影包", shaderCount, R.drawable.ic_nav_sun, new View.OnClickListener() {
            @Override public void onClick(View v) { showResources("shaders"); }
        }));
        row2.addView(statCard("资源包", packCount, R.drawable.ic_nav_box, new View.OnClickListener() {
            @Override public void onClick(View v) { showResources("packs"); }
        }));
        statsWrap.addView(row2);

        // Official home bottom row: version picker on the left, mint launch button on the right.
        LinearLayout bottom = new LinearLayout(this);
        bottom.setOrientation(LinearLayout.HORIZONTAL);
        bottom.setGravity(Gravity.CENTER_VERTICAL);
        FrameLayout.LayoutParams blp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        blp.gravity = Gravity.BOTTOM;
        blp.leftMargin = dp(18);
        blp.rightMargin = dp(18);
        blp.bottomMargin = dp(14);
        content.addView(bottom, blp);

        LinearLayout picker = new LinearLayout(this);
        picker.setOrientation(LinearLayout.HORIZONTAL);
        picker.setGravity(Gravity.CENTER_VERTICAL);
        picker.setPadding(dp(10), 0, dp(14), 0);
        picker.setBackground(bgStroke(0x8C101824, 29f, 0x3DFFFFFF, 1f));
        ImageView grass = iconView(R.drawable.ic_nav_game, 30, 0xFFFFFFFF);
        grass.setBackground(bg(0xFF3F9E62, 7f));
        grass.setPadding(dp(5), dp(5), dp(5), dp(5));
        picker.addView(grass, new LinearLayout.LayoutParams(dp(32), dp(32)));
        LinearLayout pickText = new LinearLayout(this);
        pickText.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams ptl = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        ptl.leftMargin = dp(10);
        pickText.addView(textView("Native26.3", 16f, 0xFFFFFFFF, true));
        pickText.addView(textView("Native26.3 · 单人及多人游戏", 10.5f, 0xD9FFFFFF, false));
        picker.addView(pickText, ptl);
        picker.addView(textView("⌄", 17f, 0xFFFFFFFF, true));
        picker.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { showVersions(); }
        });
        bottom.addView(picker, new LinearLayout.LayoutParams(dp(300), dp(58)));

        View spacer = new View(this);
        bottom.addView(spacer, new LinearLayout.LayoutParams(0, 1, 1f));

        LinearLayout launch = new LinearLayout(this);
        launch.setOrientation(LinearLayout.HORIZONTAL);
        launch.setGravity(Gravity.CENTER);
        GradientDrawable lbg = new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM,
                new int[]{0xFF278962, 0xFF1D6E52});
        lbg.setCornerRadius(dp(24));
        lbg.setStroke(Math.max(1, dp(1)), 0x22FFFFFF);
        launch.setBackground(lbg);
        launch.setElevation(dp(4));
        TextView launchText = textView("▶  启动游戏", 20f, 0xFFFFFFFF, true);
        launch.addView(launchText);
        launch.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { launchGame(); }
        });
        bottom.addView(launch, new LinearLayout.LayoutParams(dp(196), dp(54)));

        setContentView(root);
    }

    private void addAccountSkinModel(FrameLayout root) {
        JSONObject store = loadStore();
        JSONObject acc = store.optJSONObject("active");
        String name = acc == null ? "" : str(acc, "name");
        if (name.isEmpty()) name = str(store, "offline_name");
        if (name.isEmpty()) name = "Player";
        String kind = acc == null ? "" : str(acc, "kind");
        String uuid = acc == null ? "" : str(acc, "uuid");
        if (!"microsoft".equals(kind)) uuid = "";
        final String finalName = name;
        final String finalUuid = uuid;

        int sw = getResources().getDisplayMetrics().widthPixels;
        int sh = getResources().getDisplayMetrics().heightPixels;
        // Same mapping as before: a point on the 2048x1152 background plate
        // under CENTER_CROP. The official iOS home places the feet at about
        // x=0.20 of the content width; on our sky-island plate that is the flat
        // grass in front of the trunk around (832, 758).
        float bgScale = Math.max(sw / 2048f, sh / 1152f);
        float bgDx = (sw - 2048f * bgScale) / 2f;
        float bgDy = (sh - 1152f * bgScale) / 2f;
        Bitmap bg = getHomeBgBitmap();
        Bitmap defaultSkin = assetBitmap("ui/default_skin.png");
        final SkinModelView player = new SkinModelView(this, defaultSkin, bg, bgScale);

        String key = sha1Hex((finalUuid.isEmpty() ? "name:" : "uuid:") + (finalUuid.isEmpty() ? finalName : finalUuid));
        final File cache = new File(getCacheDir(), "skin_tex_" + key + ".png");
        Bitmap cached = cache.isFile() ? BitmapFactory.decodeFile(cache.getAbsolutePath()) : null;
        if (cached != null && cached.getWidth() >= 64 && cached.getHeight() >= 32) {
            player.setSkin(cached);
        }

        int centerX = Math.round(bgDx + 832f * bgScale);
        int footY = Math.round(bgDy + 758f * bgScale);
        int vw = Math.round(240f * bgScale);
        int vh = Math.round(352f * bgScale);
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(vw, vh);
        lp.gravity = Gravity.TOP | Gravity.START;
        lp.leftMargin = centerX - vw / 2;
        lp.topMargin = footY - Math.round(336f * bgScale);
        root.addView(player, lp);

        boolean stale = cached == null || (System.currentTimeMillis() - cache.lastModified() > 12L * 3600L * 1000L);
        if (!stale) return;
        pool.execute(new Runnable() {
            @Override public void run() {
                try {
                    final Bitmap bmp = fetchSkinTexture(finalName, finalUuid);
                    if (bmp == null) return;
                    try {
                        FileOutputStream out = new FileOutputStream(cache);
                        try { bmp.compress(Bitmap.CompressFormat.PNG, 100, out); out.flush(); }
                        finally { out.close(); }
                    } catch (Exception ignored) {}
                    ui.post(new Runnable() {
                        @Override public void run() { player.setSkin(bmp); }
                    });
                } catch (Exception ignored) {}
            }
        });
    }

    private Bitmap getHomeBgBitmap() {
        if (homeBgBitmap == null || homeBgBitmap.isRecycled()) {
            homeBgBitmap = assetBitmap("ui/home_bg.jpg");
        }
        return homeBgBitmap;
    }

    /** Fetches the raw 64x64 skin texture, like the official iOS home player. */
    private Bitmap fetchSkinTexture(String name, String uuid) {
        String id = uuid;
        if (id.isEmpty()) {
            HttpURLConnection c = null;
            try {
                URL u = new URL("https://api.mojang.com/users/profiles/minecraft/"
                        + URLEncoder.encode(name, "UTF-8").replace("+", "%20"));
                c = (HttpURLConnection) u.openConnection();
                c.setConnectTimeout(5000);
                c.setReadTimeout(6000);
                c.setRequestProperty("User-Agent", "NCLRLauncher/0.5");
                if (c.getResponseCode() == 200) {
                    InputStream in = c.getInputStream();
                    String txt;
                    try { txt = new String(readAll(in), Charset.forName("UTF-8")); } finally { in.close(); }
                    JSONObject o = new JSONObject(txt);
                    id = str(o, "id");
                }
            } catch (Exception ignored) {
            } finally {
                if (c != null) c.disconnect();
            }
        }
        if (id == null || id.isEmpty()) return null;
        HttpURLConnection c = null;
        try {
            URL u = new URL("https://crafatar.com/skins/" + id);
            c = (HttpURLConnection) u.openConnection();
            c.setConnectTimeout(6000);
            c.setReadTimeout(12000);
            c.setRequestProperty("User-Agent", "Mozilla/5.0 (Android) NCLRLauncher/0.5");
            if (c.getResponseCode() != 200) return null;
            InputStream in = c.getInputStream();
            try {
                byte[] data = readAll(in);
                Bitmap bmp = BitmapFactory.decodeByteArray(data, 0, data.length);
                if (bmp == null || bmp.getWidth() < 64 || bmp.getHeight() < 32) return null;
                return bmp;
            } finally {
                in.close();
            }
        } catch (Exception e) {
            return null;
        } finally {
            if (c != null) c.disconnect();
        }
    }

    private static String sha1Hex(String s) {
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-1");
            byte[] d = md.digest(s.getBytes(Charset.forName("UTF-8")));
            StringBuilder sb = new StringBuilder();
            for (byte b : d) sb.append(String.format(Locale.ROOT, "%02x", b & 0xFF));
            return sb.toString();
        } catch (Exception e) {
            return "skin";
        }
    }
    private LinearLayout statCard(String title, int value, int iconRes, View.OnClickListener l) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.HORIZONTAL);
        card.setGravity(Gravity.CENTER_VERTICAL);
        card.setPadding(dp(12), 0, dp(8), 0);
        card.setBackground(bgStroke(0x99506F8F, 20f, 0x40FFFFFF, 1f));
        card.addView(iconView(iconRes, 27, 0xFFFFFFFF), new LinearLayout.LayoutParams(dp(30), dp(30)));
        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        clp.leftMargin = dp(8);
        col.addView(textView(title, 10.5f, 0xE6FFFFFF, true));
        TextView num = textView(String.valueOf(value), 21f, 0xFFFFFFFF, true);
        num.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        col.addView(num);
        card.addView(col, clp);
        card.addView(textView("›", 17f, 0xCCFFFFFF, true));
        card.setOnClickListener(l);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(dp(132), dp(58));
        lp.leftMargin = dp(4);
        lp.rightMargin = dp(4);
        lp.topMargin = dp(4);
        lp.bottomMargin = dp(4);
        card.setLayoutParams(lp);
        return card;
    }
    private int countFiles(File dir, String suffix) {
        if (dir == null || !dir.isDirectory()) return 0;
        File[] fs = dir.listFiles();
        if (fs == null) return 0;
        int n = 0;
        for (File f : fs) {
            if (f.isFile() && f.getName().toLowerCase(Locale.ROOT).endsWith(suffix)) n++;
        }
        return n;
    }

    private int countPacks(File dir) {
        if (dir == null || !dir.isDirectory()) return 0;
        int n = 0;
        File[] fs = dir.listFiles();
        if (fs == null) return 0;
        for (File f : fs) {
            if (f.isFile() && !f.getName().startsWith(".")) n++;
        }
        return n;
    }

    private void ensureWasmStdAssets() {
        try {
            File dir = new File(getFilesDir(), "horizon/wasm-std");
            if (!dir.isDirectory() && !dir.mkdirs()) return;
            // Keep parity with iOS: the manifest lists the current std plus the three
            // historical numeric-SDK members; all of them must be staged on device.
            String[] names = {
                    "manifest.json",
                    "horizon-wasm-std-1.99.1.wasm",
                    "horizon-wasm-std-69ab572-legacy.wasm",
                    "horizon-wasm-std-1.99.1_legacy-darwin.wasm",
                    "horizon-wasm-std-1.99.1_legacy-linux.wasm"
            };
            for (String name : names) {
                File out = new File(dir, name);
                if (out.isFile() && out.length() > 0) continue;
                InputStream in = null;
                try {
                    in = getAssets().open("horizon-wasm-std/" + name);
                    File tmp = new File(dir, name + ".hpart");
                    FileOutputStream fo = new FileOutputStream(tmp);
                    try {
                        fo.write(readAll(in));
                        fo.flush();
                    } finally {
                        fo.close();
                    }
                    if (out.exists()) out.delete();
                    if (!tmp.renameTo(out)) tmp.delete();
                } catch (Exception missing) {
                    android.util.Log.w("NCLR-Launcher", "wasm std asset missing: " + name, missing);
                } finally {
                    if (in != null) try { in.close(); } catch (Exception ignored) {}
                }
            }
        } catch (Exception e) {
            android.util.Log.w("NCLR-Launcher", "copy wasm std assets failed", e);
        }
    }

    void launchGame() {
        if (launching) return;
        launching = true;
        applyLaunchSettings();
        ensureWasmStdAssets();
        TouchLayoutEditor.ensureDefault(gameDir);
        showLaunchSplash();
        ui.postDelayed(new Runnable() {
            @Override public void run() {
                if (isFinishing() || isDestroyed()) return;
                startNativeGame();
            }
        }, 1150);
    }

    /** Official NCLR / Rust launcher mark shown while the Horizon engine starts. */
    private void showLaunchSplash() {
        if (launchSplash != null) {
            ViewGroup oldParent = launchSplash.getParent() instanceof ViewGroup
                    ? (ViewGroup) launchSplash.getParent() : null;
            if (oldParent != null) oldParent.removeView(launchSplash);
            launchSplash = null;
        }
        FrameLayout splash = new FrameLayout(this);
        splash.setBackground(bgGradient(0xFF071019, 0xFF101E2A, 0f));
        splash.setClickable(true);
        LinearLayout center = new LinearLayout(this);
        center.setOrientation(LinearLayout.VERTICAL);
        center.setGravity(Gravity.CENTER_HORIZONTAL);

        ImageView icon = new ImageView(this);
        Bitmap brand = assetBitmap("ui/brand_icon_dark.png");
        if (brand != null) icon.setImageBitmap(brand);
        icon.setScaleType(ImageView.ScaleType.FIT_CENTER);
        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(dp(96), dp(96));
        ilp.gravity = Gravity.CENTER_HORIZONTAL;
        center.addView(icon, ilp);

        TextView title = textView("NCLR", 36f, 0xFFFFFFFF, true);
        title.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tlp.topMargin = dp(14);
        center.addView(title, tlp);

        TextView sub = textView("Native Craft Launcher Rust", 13f, COL_ACCENT, false);
        sub.setGravity(Gravity.CENTER);
        center.addView(sub, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        ProgressBar bar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        bar.setIndeterminate(true);
        bar.setIndeterminateTintList(ColorStateList.valueOf(COL_ACCENT_DARK));
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(dp(220), dp(4));
        blp.topMargin = dp(26);
        center.addView(bar, blp);

        TextView status = textView("正在启动 Horizon 引擎…", 14f, COL_DIM, false);
        status.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slp.topMargin = dp(12);
        center.addView(status, slp);

        splash.addView(center, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));
        ViewGroup content = (ViewGroup) findViewById(android.R.id.content);
        if (content != null) content.addView(splash, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        launchSplash = splash;
        splash.setAlpha(0f);
        splash.animate().alpha(1f).setDuration(160).start();
    }

    private void startNativeGame() {
        try {
            Intent intent = new Intent();
            intent.setClassName(getPackageName(), "android.app.NativeActivity");
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(intent);
            overridePendingTransition(android.R.anim.fade_in, android.R.anim.fade_out);
        } catch (Exception e) {
            launching = false;
            if (launchSplash != null) {
                ViewGroup parent = launchSplash.getParent() instanceof ViewGroup
                        ? (ViewGroup) launchSplash.getParent() : null;
                if (parent != null) parent.removeView(launchSplash);
                launchSplash = null;
            }
            Toast.makeText(this, "启动游戏失败：" + e.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    // ------------------------------------------------------------------
    // Java mod migration (Fabric/Forge jar -> Horizon content .hmod)
    // ------------------------------------------------------------------

    private void applyGraphicsApi(String api, boolean notify) {
        if (!"vulkan".equals(api) && !"auto".equals(api)) api = "opengl";
        if (prefs != null) prefs.edit().putString("graphics_api", api).apply();
        try {
            File f = new File(getFilesDir(), "horizon-android.env");
            StringBuilder sb = new StringBuilder();
            if (f.isFile()) {
                BufferedReader br = new BufferedReader(new FileReader(f));
                try {
                    String line;
                    while ((line = br.readLine()) != null) {
                        if (line.trim().startsWith("HORIZON_GRAPHICS_API=")) continue;
                        sb.append(line).append('\n');
                    }
                } finally { br.close(); }
            }
            sb.append("HORIZON_GRAPHICS_API=").append(api).append('\n');
            FileOutputStream out = new FileOutputStream(f);
            try { out.write(sb.toString().getBytes("UTF-8")); out.flush(); }
            finally { out.close(); }
        } catch (Exception e) {
            android.util.Log.w("NCLR-Launcher", "write horizon-android.env failed", e);
        }
        if (notify) {
            String label = "vulkan".equals(api) ? "Vulkan" : ("auto".equals(api) ? "自动" : "OpenGL");
            toast("渲染接口已设为 " + label + "，下次启动游戏生效");
        }
    }

    private void scanModInbox() {
        if (gameDir == null || prefs == null) return;
        List<File> dirs = new ArrayList<File>();
        File ext = getExternalFilesDir(null);
        if (ext != null) dirs.add(new File(ext, "horizon-mods-inbox"));
        dirs.add(new File("/sdcard/Download/horizon-mods"));
        for (File dir : dirs) {
            File[] files;
            try { files = dir.listFiles(); } catch (Exception e) { continue; }
            if (files == null) continue;
            for (final File jar : files) {
                if (!jar.isFile()) continue;
                String ln = jar.getName().toLowerCase(Locale.ROOT);
                if (!ln.endsWith(".jar")) continue;
                final String pathKey = jar.getAbsolutePath();
                final String marker = "jar_done_" + sha1Hex(pathKey + "|" + jar.length() + "|" + jar.lastModified());
                if (prefs.getBoolean(marker, false)) continue;
                if (!autoConverting.add(pathKey)) continue;
                final String display = jar.getName();
                toast("检测到 Java 模组 " + display + "，后台迁移中…");
                pool.execute(new Runnable() {
                    @Override public void run() {
                        try {
                            final JavaModConverter.Result r = JavaModConverter.convert(
                                    jar, new File(gameDir, "horizon-mods"));
                            enableMod(r.id);
                            android.util.Log.i("NCLR-JavaImport", "inbox " + display + "\n" + r.summary());
                            prefs.edit().putBoolean(marker, true).apply();
                            try {
                                File done = new File(jar.getParentFile(), jar.getName() + ".converted");
                                if (done.exists()) done.delete();
                                jar.renameTo(done);
                            } catch (Exception ignored) {}
                            ui.post(new Runnable() {
                                @Override public void run() {
                                    toast("已迁移 " + r.name + "：方块 " + r.blocks + " · 物品 " + r.items
                                            + " · 配方 " + r.recipes + "，重启游戏后生效");
                                    if (currentPage == PAGE_RESOURCES && openItem == null) renderResourceList();
                                }
                            });
                        } catch (final Exception e) {
                            android.util.Log.e("NCLR-JavaImport", "inbox convert failed " + display, e);
                            ui.post(new Runnable() {
                                @Override public void run() {
                                    toast("迁移失败 " + display + "：" + e.getMessage());
                                }
                            });
                        } finally {
                            autoConverting.remove(pathKey);
                        }
                    }
                });
            }
        }
    }

    private void openJavaJarPicker() {
        try {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            i.putExtra(Intent.EXTRA_MIME_TYPES, new String[]{
                    "application/java-archive", "application/zip", "application/octet-stream"});
            startActivityForResult(i, REQ_JAVA_JAR);
        } catch (Exception e) {
            try {
                Intent i = new Intent(Intent.ACTION_GET_CONTENT);
                i.addCategory(Intent.CATEGORY_OPENABLE);
                i.setType("*/*");
                startActivityForResult(i, REQ_JAVA_JAR);
            } catch (Exception e2) {
                toast("无法打开文件选择器：" + e2.getMessage());
            }
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != REQ_JAVA_JAR || resultCode != RESULT_OK || data == null || data.getData() == null) {
            return;
        }
        try {
            InputStream in = getContentResolver().openInputStream(data.getData());
            if (in == null) throw new Exception("无法读取所选文件");
            File tmp = new File(getCacheDir(), "nclr-java-import.jar");
            FileOutputStream out = new FileOutputStream(tmp);
            try {
                byte[] buf = new byte[32768];
                int n;
                while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
                out.flush();
            } finally {
                try { in.close(); } catch (Exception ignored) {}
                try { out.close(); } catch (Exception ignored) {}
            }
            importJavaJar(tmp, false);
        } catch (Exception e) {
            toast("读取 Java 模组失败：" + e.getMessage());
        }
    }

    private void importJavaJar(final File jar, final boolean silent) {
        if (!silent) setResStatus("正在解析 Java 模组并生成 Horizon 内容模组…", COL_ACCENT);
        toast("开始迁移 Java 模组…");
        pool.execute(new Runnable() {
            @Override public void run() {
                try {
                    final JavaModConverter.Result r = JavaModConverter.convert(
                            jar, new File(gameDir, "horizon-mods"));
                    enableMod(r.id);
                    android.util.Log.i("NCLR-JavaImport", r.summary());
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (silent) {
                                toast("已转换 " + r.name + "：方块 " + r.blocks + " · 物品 " + r.items
                                        + " · 配方 " + r.recipes);
                                showMain();
                            } else {
                                setResStatus("已导入 " + r.name + " · 方块 " + r.blocks
                                        + " · 物品 " + r.items + " · 配方 " + r.recipes, COL_ACCENT);
                                try {
                                    new AlertDialog.Builder(LauncherActivity.this)
                                            .setTitle("迁移完成：" + r.name)
                                            .setMessage(r.summary())
                                            .setPositiveButton("好", null)
                                            .show();
                                } catch (Exception ignored) {}
                            }
                        }
                    });
                } catch (final Exception e) {
                    android.util.Log.e("NCLR-JavaImport", "convert failed", e);
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (!silent) setResStatus("迁移失败：" + e.getMessage(), COL_ERR);
                            toast("迁移失败：" + e.getMessage());
                            try {
                                new AlertDialog.Builder(LauncherActivity.this)
                                        .setTitle("无法迁移这个 Java 模组")
                                        .setMessage("原因：" + e.getMessage()
                                                + "\n\n当前工具迁移数据内容（方块/物品/配方/材质）。\n需要模组提供 Fabric/Forge 元数据和 assets/data 资源。")
                                        .setPositiveButton("好", null)
                                        .show();
                            } catch (Exception ignored) {}
                        }
                    });
                }
            }
        });
    }

    // ------------------------------------------------------------------
    // Account page
    // ------------------------------------------------------------------

    private void showAccount() {
        currentPage = PAGE_ACCOUNT;
        hideSystemUi();
        loginCancelled = false;
        loginRunning = false;
        FrameLayout root = shell(8);
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        root.addView(scroll, shellContentLp());

        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setPadding(dp(20), dp(14), dp(20), dp(20));
        scroll.addView(col, new ScrollView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // header
        LinearLayout head = new LinearLayout(this);
        head.setOrientation(LinearLayout.HORIZONTAL);
        head.setGravity(Gravity.CENTER_VERTICAL);
        TextView title = heading("账号管理");
        head.addView(title, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        col.addView(head, lpMatch(-1));

        JSONObject store = loadStore();
        String curName = activeName(store);
        String curKind = activeKind(store);

        // current account card
        LinearLayout cur = card();
        LinearLayout.LayoutParams curLp = lpMatch(-1);
        curLp.topMargin = dp(12);
        col.addView(cur, curLp);
        cur.addView(label("当前生效账号"));
        if (curName.isEmpty()) {
            cur.addView(textView("未登录 · 默认离线名字", 20f, COL_WARN, true));
        } else {
            cur.addView(textView(curName + "  ·  " + ("microsoft".equals(curKind) ? "Microsoft 正版" : "离线模式"),
                    20f, COL_TEXT, true));
            cur.addView(textView("账号保存在 nclr-accounts.json，启动游戏时自动注入。", 12f, COL_DIM, false));
        }

        // offline card
        LinearLayout offCard = card();
        LinearLayout.LayoutParams offLp = lpMatch(-1);
        offLp.topMargin = dp(10);
        col.addView(offCard, offLp);
        offCard.addView(heading("离线模式"));
        offCard.addView(textView("离线名字仅用于单人游戏和离线服务器，3–16 位字母/数字/下划线。", 12f, COL_DIM, false));
        final EditText nameEdit = new EditText(this);
        nameEdit.setSingleLine(true);
        nameEdit.setHint("离线名字");
        nameEdit.setText(str(store, "offline_name").isEmpty() ? "Player" : str(store, "offline_name"));
        nameEdit.setTextColor(COL_TEXT);
        nameEdit.setHintTextColor(0xFF6F7F96);
        nameEdit.setTextSize(16f);
        nameEdit.setBackground(bgStroke(0xFF141B27, 8f, COL_BTN_STROKE, 1f));
        nameEdit.setPadding(dp(12), dp(8), dp(12), dp(8));
        LinearLayout.LayoutParams neLp = lpMatch(44);
        neLp.topMargin = dp(8);
        offCard.addView(nameEdit, neLp);
        Button offBtn = accentButton("使用离线账号", 42, new View.OnClickListener() {
            @Override public void onClick(View v) {
                String n = nameEdit.getText().toString().trim();
                if (!validOfflineName(n)) {
                    toast("离线名字需为 3–16 位字母、数字或下划线");
                    return;
                }
                try {
                    JSONObject s = loadStore();
                    s.put("offline_name", n);
                    JSONObject a = new JSONObject();
                    a.put("kind", "offline");
                    a.put("name", n);
                    a.put("expires_at", 0);
                    s.put("active", a);
                    saveStore(s);
                    toast("已切换到离线账号：" + n);
                    showAccount();
                } catch (Exception e) {
                    toast("保存失败：" + e.getMessage());
                }
            }
        });
        LinearLayout.LayoutParams obLp = lpMatch(42);
        obLp.topMargin = dp(8);
        offCard.addView(offBtn, obLp);

        // microsoft card
        LinearLayout msCard = card();
        LinearLayout.LayoutParams msLp = lpMatch(-1);
        msLp.topMargin = dp(10);
        col.addView(msCard, msLp);
        msCard.addView(heading("Microsoft 正版登录"));
        msCard.addView(textView("采用设备代码登录（浏览器输入代码），需要自己的 Azure 应用 Client ID（36 位 GUID）。", 12f, COL_DIM, false));

        final EditText cidEdit = new EditText(this);
        cidEdit.setSingleLine(true);
        cidEdit.setHint("Azure Client ID（xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx）");
        String savedCid = str(store, "client_id");
        if (savedCid.isEmpty()) savedCid = clientIdFromEnv();
        cidEdit.setText(savedCid);
        cidEdit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);
        cidEdit.setTextColor(COL_TEXT);
        cidEdit.setHintTextColor(0xFF6F7F96);
        cidEdit.setTextSize(15f);
        cidEdit.setBackground(bgStroke(0xFF141B27, 8f, COL_BTN_STROKE, 1f));
        cidEdit.setPadding(dp(12), dp(8), dp(12), dp(8));
        LinearLayout.LayoutParams cidLp = lpMatch(44);
        cidLp.topMargin = dp(8);
        msCard.addView(cidEdit, cidLp);

        loginStatusView = textView("", 13f, COL_DIM, false);
        loginCodeView = textView("", 30f, COL_TEXT, true);
        loginCodeView.setGravity(Gravity.CENTER);
        loginCodeView.setPadding(dp(8), dp(8), dp(8), dp(8));
        loginCodeView.setBackground(bgStroke(0xFF141B27, 8f, COL_BTN_STROKE, 1f));
        loginCodeView.setVisibility(View.GONE);
        loginUriView = textView("", 12f, COL_ACCENT, false);
        loginUriView.setVisibility(View.GONE);

        final Button startBtn = accentButton("开始 Microsoft 登录", 44, null);
        startBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                startMicrosoftLogin(cidEdit.getText().toString().trim());
            }
        });
        LinearLayout.LayoutParams sbLp = lpMatch(44);
        sbLp.topMargin = dp(8);
        msCard.addView(startBtn, sbLp);
        msCard.addView(loginStatusView, lpMatch(-1));
        msCard.addView(loginCodeView, lpMatch(-1));
        msCard.addView(loginUriView, lpMatch(-1));

        final LinearLayout waitButtons = new LinearLayout(this);
        waitButtons.setOrientation(LinearLayout.HORIZONTAL);
        Button copyCode = smallButton("复制代码", 38, new View.OnClickListener() {
            @Override public void onClick(View v) { copyToClipboard(loginCodeView.getText().toString(), "登录代码"); }
        });
        Button copyUri = smallButton("复制网址", 38, new View.OnClickListener() {
            @Override public void onClick(View v) { copyToClipboard(loginUriView.getText().toString(), "登录网址"); }
        });
        Button openUri = smallButton("打开浏览器", 38, new View.OnClickListener() {
            @Override public void onClick(View v) {
                String u = loginUriView.getText().toString();
                if (!u.isEmpty()) {
                    try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(u))); } catch (Exception ignored) {}
                }
            }
        });
        Button cancelBtn = smallButton("取消登录", 38, new View.OnClickListener() {
            @Override public void onClick(View v) { cancelLogin(); }
        });
        LinearLayout.LayoutParams wbLp = new LinearLayout.LayoutParams(0, dp(38), 1f);
        wbLp.rightMargin = dp(6);
        waitButtons.addView(copyCode, wbLp);
        LinearLayout.LayoutParams wb2 = new LinearLayout.LayoutParams(0, dp(38), 1f);
        wb2.rightMargin = dp(6);
        waitButtons.addView(copyUri, wb2);
        LinearLayout.LayoutParams wb3 = new LinearLayout.LayoutParams(0, dp(38), 1f);
        wb3.rightMargin = dp(6);
        waitButtons.addView(openUri, wb3);
        waitButtons.addView(cancelBtn, new LinearLayout.LayoutParams(0, dp(38), 1f));
        waitButtons.setVisibility(View.GONE);
        LinearLayout.LayoutParams wbLp0 = lpMatch(38);
        wbLp0.topMargin = dp(8);
        msCard.addView(waitButtons, wbLp0);
        loginButtonsRef = waitButtons;

        setContentView(root);
    }

    private LinearLayout loginButtonsRef;

    private void startMicrosoftLogin(String clientId) {
        if (loginRunning) return;
        clientId = cleanClientId(clientId);
        if (clientId.isEmpty() || !clientIdLooksValid(clientId)) {
            toast("请先填写有效的 Azure Client ID（36 位 GUID）");
            return;
        }
        try {
            JSONObject s = loadStore();
            s.put("client_id", clientId);
            saveStore(s);
        } catch (Exception ignored) {}
        loginCancelled = false;
        loginRunning = true;
        if (loginStatusView != null) {
            loginStatusView.setTextColor(COL_DIM);
            loginStatusView.setText("正在向 Microsoft 申请设备登录代码…");
        }
        if (loginButtonsRef != null) loginButtonsRef.setVisibility(View.GONE);
        if (loginCodeView != null) loginCodeView.setVisibility(View.GONE);
        if (loginUriView != null) loginUriView.setVisibility(View.GONE);
        final String cid = clientId;
        pool.execute(new Runnable() {
            @Override public void run() {
                try {
                    Resp r = postForm("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode",
                            "client_id=" + urlEncode(cid) + "&scope=" + urlEncode("XboxLive.signin offline_access"));
                    JSONObject v = parseObject(r.text);
                    if (r.code != 200) throw new Exception("申请登录代码失败（HTTP " + r.code + "）：" + oauthError(v));
                    final String deviceCode = str(v, "device_code");
                    final String userCode = str(v, "user_code");
                    String uri = str(v, "verification_uri");
                    if (uri.isEmpty()) uri = str(v, "verification_url");
                    int interval = v.optInt("interval", 5);
                    if (interval < 2) interval = 2;
                    if (interval > 30) interval = 30;
                    final int pollInterval = interval;
                    final int expires = v.optInt("expires_in", 900);
                    if (deviceCode.isEmpty() || userCode.isEmpty() || uri.isEmpty()) {
                        throw new Exception("Microsoft 未返回完整登录代码");
                    }
                    final String verificationUri = uri;
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (loginStatusView != null) {
                                loginStatusView.setText("请在浏览器打开下面的网址并输入代码（等待网页授权）…");
                            }
                            if (loginCodeView != null) {
                                loginCodeView.setText(userCode);
                                loginCodeView.setVisibility(View.VISIBLE);
                            }
                            if (loginUriView != null) {
                                loginUriView.setText(verificationUri);
                                loginUriView.setVisibility(View.VISIBLE);
                            }
                            if (loginButtonsRef != null) loginButtonsRef.setVisibility(View.VISIBLE);
                        }
                    });
                    long deadline = System.currentTimeMillis() + expires * 1000L;
                    String msAccess = "";
                    String msRefresh = "";
                    while (!loginCancelled && System.currentTimeMillis() < deadline) {
                        try { Thread.sleep(pollInterval * 1000L); } catch (InterruptedException ie) { break; }
                        if (loginCancelled) break;
                        Resp tr = postForm("https://login.microsoftonline.com/consumers/oauth2/v2.0/token",
                                "grant_type=" + urlEncode("urn:ietf:params:oauth:grant-type:device_code")
                                        + "&client_id=" + urlEncode(cid)
                                        + "&device_code=" + urlEncode(deviceCode));
                        JSONObject tv = parseObject(tr.text);
                        if (tr.code == 200) {
                            msAccess = str(tv, "access_token");
                            msRefresh = str(tv, "refresh_token");
                            if (msAccess.isEmpty() || msRefresh.isEmpty()) {
                                throw new Exception("Microsoft 未返回完整令牌");
                            }
                            break;
                        }
                        String err = str(tv, "error");
                        if ("authorization_pending".equals(err)) continue;
                        if ("slow_down".equals(err)) {
                            try { Thread.sleep(2000L); } catch (InterruptedException ignored) {}
                            continue;
                        }
                        if ("expired_token".equals(err)) throw new Exception("登录代码已过期，请重新点击登录");
                        if ("authorization_declined".equals(err)) throw new Exception("你已在网页上取消授权");
                        throw new Exception("登录未完成：" + oauthError(tv));
                    }
                    if (loginCancelled) return;
                    if (msAccess.isEmpty()) throw new Exception("登录超时，请重新点击登录");
                    updateLoginStatus("正在完成 Xbox Live 认证…");
                    JSONObject account = minecraftAccount(msAccess, msRefresh);
                    if (account == null) return;
                    JSONObject s = loadStore();
                    s.put("active", account);
                    saveStore(s);
                    loginRunning = false;
                    final String finalName = str(account, "name");
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (loginStatusView != null) {
                                loginStatusView.setTextColor(COL_ACCENT);
                                loginStatusView.setText("登录成功：" + finalName + "。返回主界面即可启动游戏。");
                            }
                            if (loginCodeView != null) loginCodeView.setVisibility(View.GONE);
                            if (loginUriView != null) loginUriView.setVisibility(View.GONE);
                            if (loginButtonsRef != null) loginButtonsRef.setVisibility(View.GONE);
                            toast("登录成功：" + finalName);
                        }
                    });
                } catch (final Exception e) {
                    loginRunning = false;
                    if (loginCancelled) return;
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (loginStatusView != null) {
                                loginStatusView.setTextColor(COL_ERR);
                                loginStatusView.setText("登录失败：" + e.getMessage());
                            }
                            if (loginButtonsRef != null) loginButtonsRef.setVisibility(View.GONE);
                            if (loginCodeView != null) loginCodeView.setVisibility(View.GONE);
                            if (loginUriView != null) loginUriView.setVisibility(View.GONE);
                        }
                    });
                }
            }
        });
    }

    private void updateLoginStatus(final String text) {
        ui.post(new Runnable() {
            @Override public void run() {
                if (loginStatusView != null) {
                    loginStatusView.setTextColor(COL_DIM);
                    loginStatusView.setText(text);
                }
            }
        });
    }

    private void cancelLogin() {
        loginCancelled = true;
        loginRunning = false;
    }

    private JSONObject minecraftAccount(String msAccess, String msRefresh) throws Exception {
        JSONObject props = new JSONObject();
        props.put("AuthMethod", "RPS");
        props.put("SiteName", "user.auth.xboxlive.com");
        props.put("RpsTicket", "d=" + msAccess);
        JSONObject xblBody = new JSONObject();
        xblBody.put("Properties", props);
        xblBody.put("RelyingParty", "http://auth.xboxlive.com");
        xblBody.put("TokenType", "JWT");
        Resp xr = postJson("https://user.auth.xboxlive.com/user/authenticate", xblBody.toString(), null);
        JSONObject xv = parseObject(xr.text);
        String xblToken = xr.code == 200 ? str(xv, "Token") : "";
        if (xblToken.isEmpty()) throw new Exception("Xbox Live 拒绝了登录（HTTP " + xr.code + "）");

        JSONObject xstsProps = new JSONObject();
        xstsProps.put("SandboxId", "RETAIL");
        JSONArray ut = new JSONArray();
        ut.put(xblToken);
        xstsProps.put("UserTokens", ut);
        JSONObject xstsBody = new JSONObject();
        xstsBody.put("Properties", xstsProps);
        xstsBody.put("RelyingParty", "rp://api.minecraftservices.com/");
        xstsBody.put("TokenType", "JWT");
        Resp sr = postJson("https://xsts.auth.xboxlive.com/xsts/authorize", xstsBody.toString(), null);
        JSONObject sv = parseObject(sr.text);
        long xerr = sv.optLong("XErr", 0);
        if (xerr != 0) {
            String why;
            if (xerr == 2148916233L) why = "该微软账号还没有 Xbox 档案，请先登录一次 xbox.com 创建档案";
            else if (xerr == 2148916235L) why = "你所在的地区无法使用 Xbox Live";
            else if (xerr == 2148916236L || xerr == 2148916237L) why = "该账号需要先在 xbox.com 完成成人验证";
            else if (xerr == 2148916238L) why = "这是儿童账号，需要成人将其加入 Microsoft 家庭组";
            else why = "Xbox Live 拒绝了登录（错误代码 " + xerr + "）";
            throw new Exception(why);
        }
        String xstsToken = sr.code == 200 ? str(sv, "Token") : "";
        String uhs = "";
        String xuid = "";
        JSONObject dc = sv.optJSONObject("DisplayClaims");
        if (dc != null) {
            JSONArray xui = dc.optJSONArray("xui");
            if (xui != null && xui.length() > 0) {
                JSONObject first = xui.optJSONObject(0);
                if (first != null) {
                    uhs = str(first, "uhs");
                    xuid = str(first, "xid");
                }
            }
        }
        if (xstsToken.isEmpty() || uhs.isEmpty()) {
            throw new Exception("Xbox Live 拒绝了登录（HTTP " + sr.code + "）");
        }
        String xtoken = "XBL3.0 x=" + uhs + ";" + xstsToken;
        String mcToken = "";
        long expiresIn = 86400;
        JSONObject launcherBody = new JSONObject();
        launcherBody.put("xtoken", xtoken);
        launcherBody.put("platform", "PC_LAUNCHER");
        Resp lr = postJson("https://api.minecraftservices.com/launcher/login", launcherBody.toString(), null);
        JSONObject lv = parseObject(lr.text);
        if (!str(lv, "access_token").isEmpty()) {
            mcToken = str(lv, "access_token");
            expiresIn = lv.optLong("expires_in", 86400);
        } else {
            JSONObject classic = new JSONObject();
            classic.put("identityToken", xtoken);
            Resp mr = postJson("https://api.minecraftservices.com/authentication/login_with_xbox", classic.toString(), null);
            JSONObject mv = parseObject(mr.text);
            mcToken = str(mv, "access_token");
            if (mcToken.isEmpty()) {
                throw new Exception("Minecraft 登录失败（HTTP " + mr.code + "）：" + oauthError(mv));
            }
            expiresIn = mv.optLong("expires_in", 86400);
        }
        updateLoginStatus("正在检查游戏所有权与角色档案…");
        Resp er = get("https://api.minecraftservices.com/entitlements/mcstore", "Bearer " + mcToken);
        if (er.code == 401) throw new Exception("Minecraft 令牌无效，请重新登录");
        if (er.code != 200) throw new Exception("检查游戏所有权失败（HTTP " + er.code + "）");
        boolean owns = false;
        JSONObject ev = parseObject(er.text);
        JSONArray items = ev.optJSONArray("items");
        if (items != null) {
            for (int i = 0; i < items.length(); i++) {
                JSONObject it = items.optJSONObject(i);
                String nm = it == null ? "" : str(it, "name");
                if ("game_minecraft".equals(nm) || "product_minecraft".equals(nm)) owns = true;
            }
        }
        if (!owns) throw new Exception("该微软账号没有购买 Minecraft: Java 版（也不在 Game Pass 内）");
        Resp pr = get("https://api.minecraftservices.com/minecraft/profile", "Bearer " + mcToken);
        if (pr.code == 404) throw new Exception("该账号尚未创建 Minecraft 角色名，请先在官网创建");
        if (pr.code != 200) throw new Exception("读取 Minecraft 档案失败（HTTP " + pr.code + "）");
        JSONObject pv = parseObject(pr.text);
        String name = str(pv, "name");
        String id = str(pv, "id");
        if (name.isEmpty() || id.isEmpty()) throw new Exception("Minecraft 档案缺少名字或 UUID");
        if (loginCancelled) return null;

        JSONObject acc = new JSONObject();
        acc.put("kind", "microsoft");
        acc.put("name", name);
        acc.put("uuid", id.replace("-", "").toLowerCase(Locale.ROOT));
        acc.put("access_token", mcToken);
        acc.put("refresh_token", msRefresh);
        if (!xuid.isEmpty()) acc.put("xuid", xuid);
        acc.put("expires_at", nowSecs() + Math.min(expiresIn, 7L * 86400L));
        return acc;
    }

    private boolean validOfflineName(String n) {
        if (n == null) return false;
        int len = n.length();
        if (len < 3 || len > 16) return false;
        for (int i = 0; i < len; i++) {
            char c = n.charAt(i);
            if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_')) {
                return false;
            }
        }
        return true;
    }

    // ------------------------------------------------------------------
    // Official sidebar pages: instances / touch / settings
    // ------------------------------------------------------------------

    private LinearLayout pageColumn(FrameLayout root) {
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setVerticalScrollBarEnabled(false);
        root.addView(scroll, shellContentLp());
        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setPadding(dp(22), dp(16), dp(22), dp(20));
        scroll.addView(col, new ScrollView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        return col;
    }

    private void showVersions() {
        currentPage = PAGE_VERSIONS;
        currentNav = 1;
        hideSystemUi();
        FrameLayout root = shell(1);
        LinearLayout col = pageColumn(root);
        col.addView(heading("实例"), lpMatch(-1));

        LinearLayout cur = card();
        cur.setOrientation(LinearLayout.HORIZONTAL);
        cur.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams clp = lpMatch(-1);
        clp.topMargin = dp(14);
        col.addView(cur, clp);
        ImageView cube = iconView(R.drawable.ic_nav_game, 30, 0xFFFFFFFF);
        cube.setBackground(bg(0xFF3F9E62, 10f));
        cube.setPadding(dp(9), dp(9), dp(9), dp(9));
        cur.addView(cube, new LinearLayout.LayoutParams(dp(48), dp(48)));
        LinearLayout info = new LinearLayout(this);
        info.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        ilp.leftMargin = dp(12);
        info.addView(textView("Native26.3", 18f, COL_TEXT, true));
        info.addView(textView("Native26.3", 12f, COL_DIM, false));
        info.addView(textView("共享资源 · 共享按键 · 独立游戏设置", 11f, COL_DIM, false));
        cur.addView(info, ilp);
        Button curBtn = smallButton("当前", 40, new View.OnClickListener() {
            @Override public void onClick(View v) { launchGame(); }
        });
        curBtn.setLayoutParams(new LinearLayout.LayoutParams(dp(72), dp(40)));
        cur.addView(curBtn);
        Button dots = smallButton("···", 40, new View.OnClickListener() {
            @Override public void onClick(View v) { toast("实例设置：Native26.3"); }
        });
        LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(dp(44), dp(40));
        dlp.leftMargin = dp(6);
        cur.addView(dots, dlp);

        LinearLayout quick = card();
        LinearLayout.LayoutParams qlp = lpMatch(-1);
        qlp.topMargin = dp(10);
        col.addView(quick, qlp);
        quick.addView(textView("实例内容", 15.5f, COL_TEXT, true));
        int modCount = countFiles(new File(gameDir, "horizon-mods"), ".hmod");
        int shaderCount = countPacks(new File(gameDir, "shaderpacks"));
        int packCount = countPacks(new File(gameDir, "resourcepacks"));
        quick.addView(textView("已启用模组 " + modCount + "  ·  光影 " + shaderCount + "  ·  资源包 " + packCount,
                12.5f, COL_DIM, false));
        Button launch = accentButton("▶  启动游戏", 44, new View.OnClickListener() {
            @Override public void onClick(View v) { launchGame(); }
        });
        LinearLayout.LayoutParams llp = lpMatch(44);
        llp.topMargin = dp(10);
        quick.addView(launch, llp);
        Button mods = smallButton("管理模组 / 下载历史版本", 40, new View.OnClickListener() {
            @Override public void onClick(View v) { showResources("mods"); }
        });
        LinearLayout.LayoutParams mlp = lpMatch(40);
        mlp.topMargin = dp(8);
        quick.addView(mods, mlp);
        setContentView(root);
    }
    private void showTouchPage() {
        currentPage = PAGE_TOUCH;
        currentNav = 6;
        hideSystemUi();
        FrameLayout root = shell(6);
        LinearLayout col = pageColumn(root);
        col.addView(heading("触控"), lpMatch(-1));
        TextView note = textView("键位与官方 iOS 触控板对齐 · 更改后下次启动游戏生效",
                12.5f, COL_DIM, false);
        LinearLayout.LayoutParams nlp = lpMatch(-1);
        nlp.topMargin = dp(2);
        col.addView(note, nlp);
        TouchLayoutEditor.attach(this, col, gameDir, null);
        setContentView(root);
    }

    private LinearLayout segmentControl(String[] labels, int selected, final String note) {
        LinearLayout seg = new LinearLayout(this);
        seg.setOrientation(LinearLayout.HORIZONTAL);
        seg.setPadding(dp(4), dp(4), dp(4), dp(4));
        seg.setBackground(bgStroke(0xFF202833, 22f, 0x16FFFFFF, 1f));
        for (int i = 0; i < labels.length; i++) {
            final int idx = i;
            boolean active = i == selected;
            TextView item = textView(labels[i], 13.5f, active ? 0xFFFFFFFF : 0xCCFFFFFF, active);
            item.setGravity(Gravity.CENTER);
            item.setBackground(active ? bg(0xFF59616D, 18f) : bg(0x00000000, 18f));
            item.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    toast(labels[idx] + "（当前界面为预览，设置将在下载/主题模块接入后生效）");
                }
            });
            LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(0, dp(38), 1f);
            if (i > 0) ilp.leftMargin = dp(3);
            seg.addView(item, ilp);
        }
        return seg;
    }

private interface IntSelect { void onSelect(int index); }
    private interface BoolSelect { void onBool(boolean value); }
    private interface SliderFormat { String format(int progress); }
    private interface SliderCommit { void commit(int progress); }

    private LinearLayout.LayoutParams topLp(int topDp) {
        LinearLayout.LayoutParams lp = lpMatch(-1);
        lp.topMargin = dp(topDp);
        return lp;
    }

    private LinearLayout settingsSeg(String[] labels, int selected, final IntSelect cb) {
        LinearLayout seg = new LinearLayout(this);
        seg.setOrientation(LinearLayout.HORIZONTAL);
        seg.setPadding(dp(4), dp(4), dp(4), dp(4));
        seg.setBackground(bgStroke(0xFF202833, 22f, 0x16FFFFFF, 1f));
        for (int i = 0; i < labels.length; i++) {
            final int idx = i;
            final TextView item = textView(labels[i], 13f, idx == selected ? 0xFFFFFFFF : 0xCCFFFFFF, idx == selected);
            item.setGravity(Gravity.CENTER);
            item.setBackground(idx == selected ? bg(0xFF59616D, 18f) : bg(0x00000000, 18f));
            item.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    for (int j = 0; j < seg.getChildCount(); j++) {
                        View child = seg.getChildAt(j);
                        if (!(child instanceof TextView)) continue;
                        TextView tv = (TextView) child;
                        boolean on = j == idx;
                        tv.setTextColor(on ? 0xFFFFFFFF : 0xCCFFFFFF);
                        tv.setTypeface(Typeface.DEFAULT, on ? Typeface.BOLD : Typeface.NORMAL);
                        tv.setBackground(on ? bg(0xFF59616D, 18f) : bg(0x00000000, 18f));
                    }
                    cb.onSelect(idx);
                }
            });
            LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(0, dp(38), 1f);
            if (i > 0) ilp.leftMargin = dp(3);
            seg.addView(item, ilp);
        }
        return seg;
    }

    private LinearLayout settingsToggleRow(String title, String sub, boolean checked, boolean enabled,
                                           final BoolSelect cb) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(0, dp(8), 0, dp(8));
        LinearLayout texts = new LinearLayout(this);
        texts.setOrientation(LinearLayout.VERTICAL);
        texts.addView(textView(title, 14.5f, enabled ? COL_TEXT : COL_DIM, true));
        if (sub != null && !sub.isEmpty()) {
            texts.addView(textView(sub, 11.5f, COL_DIM, false));
        }
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        row.addView(texts, tlp);
        final boolean[] state = new boolean[]{checked};
        final Button sw = smallButton(checked ? "开启" : "关闭", 34, null);
        sw.setLayoutParams(new LinearLayout.LayoutParams(dp(70), dp(34)));
        sw.setBackground(bgStroke(checked ? 0xFF223B2E : COL_BTN, 17f,
                checked ? COL_ACCENT : COL_BTN_STROKE, 1f));
        sw.setTextColor(checked ? COL_ACCENT : COL_DIM);
        sw.setEnabled(enabled);
        if (!enabled) sw.setAlpha(0.5f);
        if (enabled) {
            sw.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    state[0] = !state[0];
                    boolean on = state[0];
                    sw.setText(on ? "开启" : "关闭");
                    sw.setBackground(bgStroke(on ? 0xFF223B2E : COL_BTN, 17f,
                            on ? COL_ACCENT : COL_BTN_STROKE, 1f));
                    sw.setTextColor(on ? COL_ACCENT : COL_DIM);
                    cb.onBool(on);
                }
            });
        }
        row.addView(sw);
        if (!enabled) row.setAlpha(0.65f);
        return row;
    }

    private LinearLayout settingsSlider(String label, int max, int progress,
                                        final SliderFormat fmt, final SliderCommit commit, boolean enabled) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(0, dp(6), 0, dp(4));
        TextView lab = textView(label, 13f, COL_DIM, false);
        LinearLayout.LayoutParams llp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        row.addView(lab, llp);
        final TextView value = textView(fmt.format(progress), 12.5f, COL_ACCENT, true);
        value.setGravity(Gravity.RIGHT);
        value.setMinWidth(dp(64));
        final SeekBar bar = new SeekBar(this);
        bar.setMax(Math.max(1, max));
        bar.setProgress(progress);
        bar.setEnabled(enabled);
        bar.setProgressTintList(ColorStateList.valueOf(COL_ACCENT));
        bar.setThumbTintList(ColorStateList.valueOf(COL_ACCENT));
        bar.setProgressBackgroundTintList(ColorStateList.valueOf(0x33FFFFFF));
        bar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar seekBar, int p, boolean fromUser) {
                value.setText(fmt.format(p));
            }
            @Override public void onStartTrackingTouch(SeekBar seekBar) { }
            @Override public void onStopTrackingTouch(SeekBar seekBar) {
                commit.commit(seekBar.getProgress());
            }
        });
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(0, dp(34), 1f);
        blp.leftMargin = dp(8);
        blp.rightMargin = dp(4);
        row.addView(bar, blp);
        row.addView(value, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        if (!enabled) row.setAlpha(0.55f);
        return row;
    }

    private View hDivider() {
        View v = new View(this);
        LinearLayout.LayoutParams lp = lpMatch(1);
        lp.topMargin = dp(4);
        lp.bottomMargin = dp(4);
        v.setLayoutParams(lp);
        v.setBackgroundColor(0x22FFFFFF);
        return v;
    }

    private int clampInt(int v, int lo, int hi) {
        return Math.max(lo, Math.min(hi, v));
    }

    private void showSettingsPage() {
        currentPage = PAGE_SETTINGS;
        currentNav = 7;
        hideSystemUi();
        FrameLayout root = shell(7);
        LinearLayout col = pageColumn(root);
        col.addView(heading("设置"), lpMatch(-1));

        LinearLayout look = card();
        LinearLayout.LayoutParams llp = lpMatch(-1);
        llp.topMargin = dp(14);
        col.addView(look, llp);
        look.addView(textView("外观", 12f, COL_DIM, true));
        LinearLayout seg1 = segmentControl(new String[]{"跟随系统", "深色", "浅色"}, 0, "外观");
        LinearLayout.LayoutParams s1lp = lpMatch(46);
        s1lp.topMargin = dp(8);
        look.addView(seg1, s1lp);

        LinearLayout bgRow = new LinearLayout(this);
        bgRow.setOrientation(LinearLayout.HORIZONTAL);
        bgRow.setGravity(Gravity.CENTER_VERTICAL);
        bgRow.setPadding(0, dp(12), 0, dp(2));
        bgRow.addView(iconView(R.drawable.ic_nav_box, 22, 0xFF8CFFC7),
                new LinearLayout.LayoutParams(dp(26), dp(30)));
        TextView bgLabel = textView("启动器背景", 15.5f, COL_TEXT, true);
        LinearLayout.LayoutParams bglp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        bglp.leftMargin = dp(10);
        bgRow.addView(bgLabel, bglp);
        TextView bgAction = textView("编辑背景与人物 ›", 13.5f, COL_ACCENT, false);
        bgAction.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                toast("当前已使用官方 NCLR 风格背景；自定义背景编辑将在后续版本开放");
            }
        });
        bgRow.addView(bgAction);
        look.addView(bgRow);

        LinearLayout renderer = card();
        col.addView(renderer, topLp(10));
        renderer.addView(textView("渲染接口", 12f, COL_DIM, true));
        final String[] renderKeys = new String[]{"opengl", "vulkan", "auto"};
        final String[] renderLabels = new String[]{"OpenGL", "Vulkan", "自动"};
        String curApi = prefs.getString("graphics_api", "opengl");
        int renderSel = "vulkan".equals(curApi) ? 1 : ("auto".equals(curApi) ? 2 : 0);
        LinearLayout segRender = settingsSeg(renderLabels, renderSel, new IntSelect() {
            @Override public void onSelect(int index) {
                applyGraphicsApi(renderKeys[index], true);
            }
        });
        LinearLayout.LayoutParams rslp = lpMatch(46);
        rslp.topMargin = dp(8);
        renderer.addView(segRender, rslp);
        renderer.addView(textView("OpenGL 兼容性最好，Vulkan 性能更高；切换后下次启动游戏生效。",
                12f, COL_DIM, false));

        LinearLayout ai = card();
        col.addView(ai, topLp(10));
        LinearLayout aiRow = new LinearLayout(this);
        aiRow.setOrientation(LinearLayout.HORIZONTAL);
        aiRow.setGravity(Gravity.CENTER_VERTICAL);
        aiRow.addView(iconView(R.drawable.ic_nav_sun, 22, 0xFF8CFFC7),
                new LinearLayout.LayoutParams(dp(26), dp(30)));
        TextView aiLabel = textView("AI 模型（LLM）", 16f, COL_TEXT, true);
        LinearLayout.LayoutParams ail = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        ail.leftMargin = dp(10);
        aiRow.addView(aiLabel, ail);
        TextView aiVal = textView(prefs.getString("ai_model", "deepseek-v4-pro") + " ›", 13.5f, COL_ACCENT, false);
        aiVal.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { toast("AI 模型设置：当前为占位，后续接入本地/在线模型"); }
        });
        aiRow.addView(aiVal);
        ai.addView(aiRow);
        ai.addView(textView("为模组辅助转换选择本机模型，或连接在线服务。", 12f, COL_DIM, false));

        LinearLayout res = card();
        col.addView(res, topLp(10));
        res.addView(textView("资源下载", 12f, COL_DIM, true));
        LinearLayout seg2 = segmentControl(new String[]{"官方源", "国内源"}, 1, "资源源");
        LinearLayout.LayoutParams s2lp = lpMatch(46);
        s2lp.topMargin = dp(8);
        res.addView(seg2, s2lp);
        res.addView(textView("国内源由 BMCLAPI 提供，失败时自动使用 Mojang 官方源，下次下载生效。",
                12f, COL_DIM, false));
        int conc = clampInt(prefs.getInt("download_concurrency", 64), 1, 64);
        res.addView(settingsSlider("下载并发", 63, conc - 1, new SliderFormat() {
            @Override public String format(int p) { return (p + 1) + " 路"; }
        }, new SliderCommit() {
            @Override public void commit(int p) {
                prefs.edit().putInt("download_concurrency", p + 1).apply();
            }
        }, true));
        res.addView(textView("同时下载 1–64 个资源文件，默认 64 路。修改后于下一次资源下载生效。",
                11f, COL_DIM, false));

        LinearLayout share = card();
        col.addView(share, topLp(10));
        share.addView(textView("当前实例 · Native26.3", 12f, COL_DIM, true));
        share.addView(settingsToggleRow("使用共享游戏设置",
                "启用后实例共用游戏内选项；Android 当前为单实例，偏好已保存，供后续多实例版本生效。",
                prefs.getBoolean("shared_game_settings", false), true, new BoolSelect() {
            @Override public void onBool(boolean value) {
                prefs.edit().putBoolean("shared_game_settings", value).apply();
            }
        }));

        LinearLayout servers = card();
        col.addView(servers, topLp(10));
        servers.addView(settingsToggleRow("更多版本联机",
                "Native26.3 可自动识别或手动指定服务器协议。关闭后使用 26.3 并保留每个服务器的设置。",
                prefs.getBoolean("older_servers", true), true, new BoolSelect() {
            @Override public void onBool(boolean value) {
                prefs.edit().putBoolean("older_servers", value).apply();
                writeEnvValue("HORIZON_OLDER_SERVERS", value ? "1" : "0");
                toast("更多版本联机已" + (value ? "开启" : "关闭") + "，下次启动游戏生效");
            }
        }));

        int mem = 1024;
        String memRaw = readModListValue("wasm.memory_cap_mib");
        if (memRaw != null) {
            try { mem = Integer.parseInt(memRaw.trim()); } catch (Exception ignored) {}
        } else {
            mem = prefs.getInt("wasm_memory_mib", 1024);
        }
        if (mem < 256 || mem > 4096 || mem % 256 != 0) mem = 1024;
        LinearLayout wasmMem = card();
        col.addView(wasmMem, topLp(10));
        wasmMem.addView(textView("WASM 模组内存", 12f, COL_DIM, true));
        wasmMem.addView(settingsSlider("内存上限", 15, (mem - 256) / 256, new SliderFormat() {
            @Override public String format(int p) { return (256 + p * 256) + " MB"; }
        }, new SliderCommit() {
            @Override public void commit(int p) {
                int value = 256 + p * 256;
                prefs.edit().putInt("wasm_memory_mib", value).apply();
                try { writeModListValue("wasm.memory_cap_mib", String.valueOf(value)); } catch (Exception ignored) {}
                toast("WASM 模组内存已设为 " + value + " MB，下次启动游戏生效");
            }
        }, true));
        wasmMem.addView(textView("wasm 模组共享的线性内存上限，默认 1024 MB，按 256 MB 调节。"
                + "设备内存紧张或加载 wasm 模组闪退时调低；调高只放宽上限，不会预占内存。下次启动游戏生效。",
                11f, COL_DIM, false));

        int stack = prefs.getInt("guest_stack_mib", 64);
        final int[] stacks = new int[]{32, 64, 128};
        int stackIdx = stack == 32 ? 0 : (stack == 128 ? 2 : 1);
        LinearLayout wasmStack = card();
        col.addView(wasmStack, topLp(10));
        final TextView stackTitle = textView("WASM 模组执行栈 · 当前 " + stacks[stackIdx] + " MiB", 12f, COL_DIM, true);
        wasmStack.addView(stackTitle);
        LinearLayout segStack = settingsSeg(new String[]{"低内存", "均衡", "高兼容"}, stackIdx, new IntSelect() {
            @Override public void onSelect(int idx) {
                int v = stacks[idx];
                prefs.edit().putInt("guest_stack_mib", v).apply();
                writeEnvValue("NCLR_GUEST_STACK_MIB", String.valueOf(v));
                stackTitle.setText("WASM 模组执行栈 · 当前 " + v + " MiB");
                toast("WASM 模组执行栈已设为 " + v + " MiB，下次启动游戏生效");
            }
        });
        LinearLayout.LayoutParams stlp = lpMatch(46);
        stlp.topMargin = dp(8);
        wasmStack.addView(segStack, stlp);
        wasmStack.addView(textView("默认使用均衡模式。内存紧张时可试用低内存模式；若模组提示栈溢出，请改用高兼容模式。",
                11f, COL_DIM, false));

        int budget = 0;
        String budgetRaw = readModListValue("wasm.call_budget_ms");
        if (budgetRaw != null) {
            try { budget = Integer.parseInt(budgetRaw.trim()); } catch (Exception ignored) {}
        }
        final int[] budgets = new int[]{0, 500, 2000, 8000, 15000};
        final String[] budgetLabels = new String[]{"自动", "0.5 秒", "2 秒", "8 秒", "15 秒"};
        int budgetIdx = -1;
        for (int bi = 0; bi < budgets.length; bi++) if (budgets[bi] == budget) budgetIdx = bi;
        LinearLayout wasmCall = card();
        col.addView(wasmCall, topLp(10));
        final TextView callTitle = textView("WASM 模组单次调用时限 · 当前 "
                + (budget > 0 ? budget + " ms" : "自动"), 12f, COL_DIM, true);
        wasmCall.addView(callTitle);
        LinearLayout segCall = settingsSeg(budgetLabels, budgetIdx, new IntSelect() {
            @Override public void onSelect(int idx) {
                int ms = budgets[idx];
                try {
                    writeModListValue("wasm.call_budget_ms", ms > 0 ? String.valueOf(ms) : null);
                } catch (Exception ignored) {}
                callTitle.setText("WASM 模组单次调用时限 · 当前 "
                        + (ms > 0 ? ms + " ms" : "自动"));
                toast("WASM 模组单次调用时限已设为 " + (ms > 0 ? ms + " ms" : "自动")
                        + "，下次启动游戏生效");
            }
        });
        LinearLayout.LayoutParams cblp = lpMatch(46);
        cblp.topMargin = dp(8);
        wasmCall.addView(segCall, cblp);
        wasmCall.addView(textView("自动采用同组模组声明的最长时限，未声明时为 0.5 秒。手动设置会覆盖所有模组组的普通调用时限。"
                + "导入大型模型超时可试用 8 秒，时限过长可能延长卡顿。下次启动游戏生效。",
                11f, COL_DIM, false));

        LinearLayout fx = card();
        col.addView(fx, topLp(10));
        fx.addView(textView("界面与启动", 12f, COL_DIM, true));
        fx.addView(settingsToggleRow("界面动效",
                "开启后切换页面使用淡入过渡；关闭后立即切换，以降低图形渲染开销。",
                prefs.getBoolean("page_motion", false), true, new BoolSelect() {
            @Override public void onBool(boolean value) {
                prefs.edit().putBoolean("page_motion", value).apply();
            }
        }));
        fx.addView(hDivider());
        fx.addView(settingsToggleRow("启动器开场动画",
                "开启后从桌面冷启动时显示 NCLR 开场标题约 1 秒；关闭后直接进入主页。",
                prefs.getBoolean("launch_intro", false), true, new BoolSelect() {
            @Override public void onBool(boolean value) {
                prefs.edit().putBoolean("launch_intro", value).apply();
            }
        }));

        LinearLayout gyro = card();
        col.addView(gyro, topLp(10));
        gyro.addView(textView("陀螺仪视角", 12f, COL_DIM, true));
        gyro.addView(settingsToggleRow("启用陀螺仪视角",
                "Android 原生端当前未接入陀螺仪传感器，开关仅保存偏好。",
                prefs.getBoolean("gyro_enabled", false), false, null));
        gyro.addView(settingsSlider("灵敏度", 45, 15, new SliderFormat() {
            @Override public String format(int p) { return String.format(Locale.US, "%.2f×", 0.25f + p * 0.05f); }
        }, new SliderCommit() { @Override public void commit(int p) { } }, false));

        LinearLayout mouse = card();
        col.addView(mouse, topLp(10));
        mouse.addView(textView("外接鼠标", 12f, COL_DIM, true));
        mouse.addView(textView("Android 端外接鼠标/触控板由引擎指针事件处理，灵敏度倍率暂未接入。",
                11f, COL_DIM, false));
        mouse.addView(settingsSlider("灵敏度倍率", 19, 1, new SliderFormat() {
            @Override public String format(int p) { return String.format(Locale.US, "%.2f×", 0.5f + p * 0.5f); }
        }, new SliderCommit() { @Override public void commit(int p) { } }, false));

        LinearLayout other = card();
        col.addView(other, topLp(10));
        other.addView(textView("关于", 12f, COL_DIM, true));
        other.addView(textView("NCLR Launcher · 0.5.0-android\n作者 ZRXMAXLNX、可心\n"
                + "Minecraft 是 Mojang / Microsoft 的产品；本项目不是官方产品。",
                12f, COL_DIM, false));
        other.addView(hDivider());
        other.addView(textView("账号与关于", 15.5f, COL_TEXT, true));
        JSONObject store = loadStore();
        String name = activeName(store);
        String kind = activeKind(store);
        other.addView(textView((name.isEmpty() ? "未登录" : name) + "  ·  "
                + ("microsoft".equals(kind) ? "Microsoft 正版" : "离线模式"), 12.5f, COL_DIM, false));
        Button accBtn = smallButton("账号管理 / 切换账号", 40, new View.OnClickListener() {
            @Override public void onClick(View v) { showAccount(); }
        });
        LinearLayout.LayoutParams abl = lpMatch(40);
        abl.topMargin = dp(8);
        other.addView(accBtn, abl);
        Button site = smallButton("打开官网 nclauncher.top", 40, new View.OnClickListener() {
            @Override public void onClick(View v) {
                try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(NCLR_SITE))); }
                catch (Exception ignored) {}
            }
        });
        LinearLayout.LayoutParams slp = lpMatch(40);
        slp.topMargin = dp(6);
        other.addView(site, slp);

        Button clear = smallButton("清除本地启动器数据", 42, new View.OnClickListener() {
            @Override public void onClick(View v) { confirmClearLocalData(); }
        });
        clear.setBackground(bgStroke(0x33FF5A5A, 10f, 0x66FF7B7B, 1f));
        clear.setTextColor(COL_ERR);
        LinearLayout.LayoutParams clrp = lpMatch(42);
        clrp.topMargin = dp(10);
        col.addView(clear, clrp);

        setContentView(root);
    }

    private void confirmClearLocalData() {
        try {
            new AlertDialog.Builder(this)
                    .setTitle("清除本地数据")
                    .setMessage("会删除启动器配置和游戏目录，包括存档、模组、原始 JAR、独立资源与按键配置。此操作不可恢复。")
                    .setNegativeButton("取消", null)
                    .setPositiveButton("清除", new android.content.DialogInterface.OnClickListener() {
                        @Override public void onClick(android.content.DialogInterface dialog, int which) {
                            clearLocalData();
                        }
                    })
                    .show();
        } catch (Exception ignored) {}
    }

    private void clearLocalData() {
        try { prefs.edit().clear().commit(); } catch (Exception ignored) {}
        deleteRecursive(gameDir);
        deleteRecursive(new File(getFilesDir(), "horizon/.horizon-cache"));
        applyGraphicsApi("opengl", false);
        if (!gameDir.exists()) gameDir.mkdirs();
        toast("已清除本地启动器数据");
        showMain();
    }

    private void deleteRecursive(File file) {
        if (file == null || !file.exists()) return;
        if (file.isDirectory()) {
            File[] kids = file.listFiles();
            if (kids != null) for (File kid : kids) deleteRecursive(kid);
        }
        try { file.delete(); } catch (Exception ignored) {}
    }

    /**
     * Writes `key:value` into the engine's own horizon-mods.txt. A null/empty
     * value removes the key while preserving every other line.
     */
    private void writeModListValue(String key, String value) throws Exception {
        File list = new File(gameDir, "horizon-mods.txt");
        String text = "";
        if (list.isFile()) {
            text = new String(readAll(new java.io.FileInputStream(list)), Charset.forName("UTF-8"));
        }
        StringBuilder out = new StringBuilder();
        for (String line : text.split("\r?\n", -1)) {
            if (line.isEmpty()) continue;
            int colon = line.indexOf(':');
            String k = (colon >= 0 ? line.substring(0, colon) : line).trim();
            if (k.equals(key)) continue;
            out.append(line).append('\n');
        }
        if (value != null && !value.isEmpty()) out.append(key).append(':').append(value).append('\n');
        writeFile(list, out.toString().getBytes(Charset.forName("UTF-8")));
    }

    private String readModListValue(String key) {
        try {
            File list = new File(gameDir, "horizon-mods.txt");
            if (!list.isFile()) return null;
            String text = new String(readAll(new java.io.FileInputStream(list)), Charset.forName("UTF-8"));
            String value = null;
            for (String line : text.split("\r?\n")) {
                int colon = line.indexOf(':');
                if (colon < 0) continue;
                if (line.substring(0, colon).trim().equals(key)) {
                    value = line.substring(colon + 1).trim();
                }
            }
            return value;
        } catch (Exception ignored) {
            return null;
        }
    }

    private void writeEnvValue(String key, String value) {
        try {
            File f = new File(getFilesDir(), "horizon-android.env");
            StringBuilder sb = new StringBuilder();
            if (f.isFile()) {
                BufferedReader br = new BufferedReader(new FileReader(f));
                try {
                    String line;
                    while ((line = br.readLine()) != null) {
                        if (line.trim().startsWith(key + "=")) continue;
                        sb.append(line).append('\n');
                    }
                } finally { br.close(); }
            }
            sb.append(key).append('=').append(value).append('\n');
            FileOutputStream out = new FileOutputStream(f);
            try { out.write(sb.toString().getBytes("UTF-8")); out.flush(); }
            finally { out.close(); }
        } catch (Exception e) {
            android.util.Log.w("NCLR-Launcher", "write horizon-android.env failed", e);
        }
    }

    private void applyLaunchSettings() {
        try {
            String api = prefs.getString("graphics_api", "opengl");
            if (!"vulkan".equals(api) && !"auto".equals(api)) api = "opengl";
            writeEnvValue("HORIZON_GRAPHICS_API", api);
            writeEnvValue("HORIZON_OLDER_SERVERS", prefs.getBoolean("older_servers", true) ? "1" : "0");
            int stack = prefs.getInt("guest_stack_mib", 64);
            if (stack != 32 && stack != 128) stack = 64;
            writeEnvValue("NCLR_GUEST_STACK_MIB", String.valueOf(stack));
            if (readModListValue("wasm.memory_cap_mib") == null) {
                int mem = prefs.getInt("wasm_memory_mib", 1024);
                if (mem < 256 || mem > 4096 || mem % 256 != 0) mem = 1024;
                writeModListValue("wasm.memory_cap_mib", String.valueOf(mem));
            }
            // Let the engine load the official touchpad layout/keymap from the
            // game directory, exactly like the iOS shell does.
            TouchLayoutEditor.ensureDefault(gameDir);
            writeEnvValue("HORIZON_HOME", gameDir.getAbsolutePath());
            writeEnvValue("HORIZON_IOS_TOUCH_CONTROLLER", "touchpad");
        } catch (Exception e) {
            android.util.Log.w("NCLR-Launcher", "applyLaunchSettings failed", e);
        }
    }
    // ------------------------------------------------------------------
    // Resource center page
    // ------------------------------------------------------------------

    private String resourcePageTitle() {
        if (currentNav == 5) return "下载";
        if (currentNav == 3) return "光影";
        if (currentNav == 4) return "资源包";
        return "模组";
    }

    private void showResources(String kind) {
        int nav = "shaders".equals(kind) ? 3 : ("packs".equals(kind) ? 4 : 2);
        showResources(kind, nav);
    }

    private void showDownloads() {
        showResources("mods", 5);
    }

    private void showResources(String kind, int nav) {
        currentPage = PAGE_RESOURCES;
        currentNav = nav;
        resKind = kind;
        openItem = null;
        resItems = new ArrayList<ResourceItem>();
        hideSystemUi();
        buildResourcePage();
        loadResourceList();
    }

    private void buildResourcePage() {
        FrameLayout root = shell(currentNav);
        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setPadding(dp(18), dp(14), dp(18), dp(10));
        root.addView(col, shellContentLp());

        // top row (official sidebar handles navigation back to home)
        LinearLayout head = new LinearLayout(this);
        head.setOrientation(LinearLayout.HORIZONTAL);
        head.setGravity(Gravity.CENTER_VERTICAL);
        TextView title = heading(resourcePageTitle());
        head.addView(title, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        Button refresh = smallButton("刷新", 38, new View.OnClickListener() {
            @Override public void onClick(View v) {
                if (openItem != null) {
                    showDetails(openItem);
                } else {
                    loadResourceList();
                }
            }
        });
        refresh.setLayoutParams(new LinearLayout.LayoutParams(dp(72), dp(38)));
        resRefreshButton = refresh;
        head.addView(refresh);
        col.addView(head, lpMatch(-1));

        // tabs
        LinearLayout tabs = new LinearLayout(this);
        tabs.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams tabsLp = lpMatch(40);
        tabsLp.topMargin = dp(8);
        col.addView(tabs, tabsLp);
        final String[] kinds = {"mods", "shaders", "packs"};
        final String[] labels = {"模组", "光影", "资源包"};
        for (int i = 0; i < kinds.length; i++) {
            final String k = kinds[i];
            boolean active = resKind.equals(k);
            Button tab = smallButton(active ? "● " + labels[i] : labels[i], 40, new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (!resKind.equals(k)) {
                        resKind = k;
                        openItem = null;
                        showResources(k);
                    }
                }
            });
            if (active) {
                tab.setBackground(bgStroke(0xFF23374A, 8f, COL_ACCENT, 1f));
                tab.setTextColor(COL_ACCENT);
            }
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(0, dp(40), 1f);
            if (i > 0) tlp.leftMargin = dp(6);
            tabs.addView(tab, tlp);
        }

        if ("mods".equals(resKind)) {
            LinearLayout importBox = new LinearLayout(this);
            importBox.setOrientation(LinearLayout.HORIZONTAL);
            importBox.setGravity(Gravity.CENTER_VERTICAL);
            LinearLayout.LayoutParams iblp = lpMatch(44);
            iblp.topMargin = dp(8);
            col.addView(importBox, iblp);
            Button importBtn = accentButton("＋ 导入 Java 模组 (.jar) 一键迁移", 44, new View.OnClickListener() {
                @Override public void onClick(View v) { openJavaJarPicker(); }
            });
            importBtn.setTextSize(14f);
            importBox.addView(importBtn, new LinearLayout.LayoutParams(0, dp(44), 1f));
            TextView importHint = textView("Fabric / Quilt / Forge / NeoForge", 11f, COL_DIM, false);
            LinearLayout.LayoutParams ihlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            ihlp.leftMargin = dp(10);
            importBox.addView(importHint, ihlp);
        }
        resStatusView = textView("", 13f, COL_DIM, false);
        LinearLayout.LayoutParams slp = lpMatch(-1);
        slp.topMargin = dp(6);
        slp.bottomMargin = dp(4);
        col.addView(resStatusView, slp);

        resScroll = new ScrollView(this);
        resScroll.setFillViewport(true);
        resContent = new LinearLayout(this);
        resContent.setOrientation(LinearLayout.VERTICAL);
        resContent.setPadding(0, dp(2), 0, dp(12));
        resScroll.addView(resContent, new ScrollView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        col.addView(resScroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        setContentView(root);
    }

    private void setResStatus(String text, int color) {
        resStatusText = text;
        if (resStatusView != null) {
            resStatusView.setText(text);
            resStatusView.setTextColor(color);
        }
    }

    private void loadResourceList() {
        openItem = null;
        resItems = new ArrayList<ResourceItem>();
        resContent.removeAllViews();
        setResStatus("正在加载列表…（首次可能需要几秒）", COL_DIM);
        if (resRefreshButton != null) resRefreshButton.setEnabled(false);
        final String kind = resKind;
        pool.execute(new Runnable() {
            @Override public void run() {
                try {
                    final List<ResourceItem> list = fetchList(kind);
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (resRefreshButton != null) resRefreshButton.setEnabled(true);
                            if (!resKind.equals(kind) || currentPage != PAGE_RESOURCES) return;
                            resItems = list;
                            setResStatus("共 " + list.size() + " 项 · 点击「一键安装」下载最新版，或进详情选择其他版本",
                                    COL_DIM);
                            renderResourceList();
                        }
                    });
                } catch (final Exception e) {
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (resRefreshButton != null) resRefreshButton.setEnabled(true);
                            if (!resKind.equals(kind) || currentPage != PAGE_RESOURCES) return;
                            setResStatus("加载失败：" + e.getMessage(), COL_ERR);
                            renderResourceList();
                        }
                    });
                }
            }
        });
    }

    private void renderResourceList() {
        if (resContent == null) return;
        resContent.removeAllViews();
        if (resStatusView != null) {
            resStatusView.setText(resStatusText.isEmpty() ? ("共 " + resItems.size() + " 项") : resStatusText);
            resStatusView.setTextColor(resStatusView.getCurrentTextColor());
        }
        if ("mods".equals(resKind)) {
            LinearLayout localBox = buildLocalModsSection();
            if (localBox != null) resContent.addView(localBox);
        }
        for (final ResourceItem item : resItems) {
            resContent.addView(buildResourceRow(item));
        }
        if (resItems.isEmpty()) {
            TextView empty = textView("暂无内容，可点击右上角「刷新」重试。", 14f, COL_DIM, false);
            empty.setGravity(Gravity.CENTER);
            empty.setPadding(0, dp(30), 0, dp(30));
            resContent.addView(empty);
        }
        resScroll.scrollTo(0, 0);
    }

    private LinearLayout buildResourceRow(final ResourceItem item) {
        LinearLayout card = card();
        LinearLayout.LayoutParams lp = lpMatch(-1);
        lp.bottomMargin = dp(8);
        card.setLayoutParams(lp);

        TextView title = textView(item.title, 18f, COL_TEXT, true);
        card.addView(title, lpMatch(-1));
        String meta = (item.author.isEmpty() ? "未知作者" : item.author);
        if (item.downloads > 0) meta += "  ·  下载 " + item.downloads;
        card.addView(textView(meta, 12f, COL_DIM, false), lpMatch(-1));
        if (!item.summary.isEmpty()) {
            TextView sum = textView(item.summary, 13f, 0xFFC2CDDD, false);
            sum.setMaxLines(2);
            sum.setEllipsize(TextUtils.TruncateAt.END);
            LinearLayout.LayoutParams sl = lpMatch(-1);
            sl.topMargin = dp(4);
            card.addView(sum, sl);
        }

        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams al = lpMatch(40);
        al.topMargin = dp(8);
        card.addView(actions, al);

        final Button install = new Button(this);
        install.setText(installedLabel(item));
        install.setTextSize(14f);
        install.setTextColor(0xFF0B1F12);
        install.setTypeface(Typeface.DEFAULT_BOLD);
        install.setAllCaps(false);
        install.setMinHeight(0);
        install.setMinimumHeight(0);
        install.setStateListAnimator(null);
        install.setBackground(bgGradient(0xFF4FD17B, COL_ACCENT_DARK, 8f));
        LinearLayout.LayoutParams il = new LinearLayout.LayoutParams(0, dp(40), 1f);
        il.rightMargin = dp(6);
        actions.addView(install, il);

        final Button detail = smallButton("版本 / 详情 →", 40, null);
        detail.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { showDetails(item); }
        });
        actions.addView(detail, new LinearLayout.LayoutParams(0, dp(40), 1f));

        install.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                if (!install.isEnabled()) return;
                install.setEnabled(false);
                install.setText("正在下载…");
                setResStatus("正在获取「" + item.title + "」的最新版本…", COL_DIM);
                final String kind = resKind;
                pool.execute(new Runnable() {
                    @Override public void run() {
                        try {
                            ResourceDetails d = fetchDetails(kind, item.key, item.author);
                            if (d.versions.isEmpty()) throw new Exception("没有可用版本");
                            Version ver = d.versions.get(0);
                            installVersion(kind, item.key, ver, true);
                            saveInstalled(kind, item.key, ver);
                            final Version doneVer = ver;
                            ui.post(new Runnable() {
                                @Override public void run() {
                                    install.setEnabled(true);
                                    install.setText("✓ 已安装");
                                    setResStatus("已安装「" + item.title + "」 " + doneVer.label + "（启动游戏后生效）", COL_ACCENT);
                                    toast("已安装：" + item.title + "（" + doneVer.label + "）");
                                }
                            });
                        } catch (final Exception e) {
                            ui.post(new Runnable() {
                                @Override public void run() {
                                    install.setEnabled(true);
                                    install.setText(installedLabel(item));
                                    setResStatus("安装失败：" + e.getMessage(), COL_ERR);
                                    toast("安装失败：" + e.getMessage());
                                }
                            });
                        }
                    }
                });
            }
        });
        return card;
    }

    private String installedLabel(ResourceItem item) {
        String v = prefs.getString("installed_" + resKind + "_" + item.key, "");
        return v.isEmpty() ? "一键安装" : "✓ 已安装";
    }

    private void saveInstalled(String kind, String key, Version ver) {
        prefs.edit().putString("installed_" + kind + "_" + key, ver.id + "|" + ver.label).apply();
    }

    private String installedVersionId(String kind, String key) {
        String v = prefs.getString("installed_" + kind + "_" + key, "");
        int p = v.indexOf('|');
        return p < 0 ? v : v.substring(0, p);
    }

    private void showDetails(final ResourceItem item) {
        openItem = item;
        hideSystemUi();
        buildResourcePage();
        setResStatus("正在加载项目详情…", COL_DIM);
        final String kind = resKind;
        pool.execute(new Runnable() {
            @Override public void run() {
                try {
                    final ResourceDetails d = fetchDetails(kind, item.key, item.author);
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (currentPage != PAGE_RESOURCES || openItem != item) return;
                            if (resContent == null) return;
                            resContent.removeAllViews();
                            setResStatus("项目详情 · 点击任意版本安装到游戏", COL_DIM);
                            renderDetails(item, kind, d);
                        }
                    });
                } catch (final Exception e) {
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (currentPage != PAGE_RESOURCES || openItem != item) return;
                            if (resContent == null) return;
                            resContent.removeAllViews();
                            setResStatus("加载失败：" + e.getMessage(), COL_ERR);
                            Button retry = smallButton("重新加载", 40, new View.OnClickListener() {
                                @Override public void onClick(View v) { showDetails(item); }
                            });
                            resContent.addView(retry, lpMatch(-1));
                        }
                    });
                }
            }
        });
    }

    private void renderDetails(final ResourceItem item, final String kind, ResourceDetails d) {
        LinearLayout headCard = card();
        LinearLayout.LayoutParams hl = lpMatch(-1);
        hl.bottomMargin = dp(8);
        headCard.setLayoutParams(hl);
        headCard.addView(textView(d.title.isEmpty() ? item.title : d.title, 21f, COL_TEXT, true), lpMatch(-1));
        String author = d.author.isEmpty() ? item.author : d.author;
        headCard.addView(textView(author.isEmpty() ? "未知作者" : author, 13f, COL_DIM, false), lpMatch(-1));
        String intro = d.summary.isEmpty() ? d.description : d.summary;
        if (!intro.isEmpty()) {
            LinearLayout.LayoutParams il = lpMatch(-1);
            il.topMargin = dp(6);
            headCard.addView(textView(intro, 14f, 0xFFD5DEEA, false), il);
        }
        if (!d.description.isEmpty() && !d.summary.isEmpty()) {
            LinearLayout.LayoutParams dl = lpMatch(-1);
            dl.topMargin = dp(6);
            TextView desc = textView(d.description, 13f, COL_DIM, false);
            desc.setMaxLines(8);
            desc.setEllipsize(TextUtils.TruncateAt.END);
            headCard.addView(desc, dl);
        }
        resContent.addView(headCard);

        TextView vh = heading("可用版本（点击安装）");
        LinearLayout.LayoutParams vhl = lpMatch(-1);
        vhl.topMargin = dp(6);
        vhl.bottomMargin = dp(4);
        resContent.addView(vh, vhl);
        if (d.versions.isEmpty()) {
            resContent.addView(textView("没有可用版本", 14f, COL_WARN, false));
            return;
        }
        final String currentId = installedVersionId(kind, item.key);
        for (int i = 0; i < d.versions.size(); i++) {
            final Version ver = d.versions.get(i);
            final Button vb = new Button(this);
            boolean isCurrent = ver.id != null && ver.id.equals(currentId);
            String label = (isCurrent ? "✓ " : "") + ver.label;
            vb.setText(label);
            vb.setTextSize(14f);
            vb.setTextColor(COL_TEXT);
            vb.setTypeface(Typeface.DEFAULT_BOLD);
            vb.setAllCaps(false);
            vb.setGravity(Gravity.CENTER_VERTICAL | Gravity.LEFT);
            vb.setPadding(dp(12), 0, dp(12), 0);
            vb.setMinHeight(0);
            vb.setMinimumHeight(0);
            vb.setStateListAnimator(null);
            vb.setBackground(bgStroke(isCurrent ? 0xFF223B2E : COL_BTN, 8f,
                    isCurrent ? COL_ACCENT : COL_BTN_STROKE, 1f));
            LinearLayout.LayoutParams blp = lpMatch(42);
            blp.bottomMargin = dp(6);
            vb.setLayoutParams(blp);
            vb.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (!vb.isEnabled()) return;
                    vb.setEnabled(false);
                    vb.setText("正在下载… " + ver.label);
                    setResStatus("正在下载并安装：" + ver.label, COL_DIM);
                    pool.execute(new Runnable() {
                        @Override public void run() {
                            try {
                                installVersion(kind, item.key, ver, false);
                                saveInstalled(kind, item.key, ver);
                                ui.post(new Runnable() {
                                    @Override public void run() {
                                        vb.setEnabled(true);
                                        vb.setText("✓ 已安装 · " + ver.label);
                                        vb.setBackground(bgStroke(0xFF223B2E, 8f, COL_ACCENT, 1f));
                                        setResStatus("已安装：" + d.title + " · " + ver.label + "（启动游戏后生效）", COL_ACCENT);
                                        toast("已安装：" + d.title + "（" + ver.label + "）");
                                        // refresh other rows' labels if we are still on this page
                                        if (openItem == item) {
                                            // Re-render detail so the check mark moves.
                                            showDetails(item);
                                        }
                                    }
                                });
                            } catch (final Exception e) {
                                ui.post(new Runnable() {
                                    @Override public void run() {
                                        vb.setEnabled(true);
                                        vb.setText((ver.id != null && ver.id.equals(currentId) ? "✓ " : "") + ver.label);
                                        setResStatus("安装失败：" + e.getMessage(), COL_ERR);
                                        toast("安装失败：" + e.getMessage());
                                    }
                                });
                            }
                        }
                    });
                }
            });
            resContent.addView(vb);
        }
    }

    // ------------------------------------------------------------------
    // Resource fetching
    // ------------------------------------------------------------------

    private static class ResourceItem {
        String key = "";
        String title = "";
        String author = "";
        String summary = "";
        long downloads = 0;
    }

    private static class Version {
        String id = "";
        String label = "";
        String fileName = "";
        String url = "";
        long size = 0;
        String sha1 = "";
        String sha256 = "";
        String sha512 = "";
    }

    private static class ResourceDetails {
        String title = "";
        String author = "";
        String summary = "";
        String description = "";
        List<Version> versions = new ArrayList<Version>();
    }

    private List<ResourceItem> fetchList(String kind) throws Exception {
        if ("mods".equals(kind)) {
            Resp r = get(NCLR_API + "/projects?page=1&limit=24&sort=downloads", null);
            if (r.code != 200) throw new Exception("NCLR 社区返回 HTTP " + r.code);
            JSONObject v = parseObject(r.text);
            JSONArray items = v.optJSONArray("items");
            if (items == null) throw new Exception("NCLR 社区返回格式异常（缺少 items）");
            List<ResourceItem> out = new ArrayList<ResourceItem>();
            for (int i = 0; i < items.length(); i++) {
                JSONObject it = items.optJSONObject(i);
                if (it == null) continue;
                String slug = str(it, "slug");
                if (slug.isEmpty()) continue;
                ResourceItem x = new ResourceItem();
                x.key = slug;
                String nm = str(it, "name");
                x.title = nm.isEmpty() ? slug : nm;
                String author = str(it, "titleAuthor");
                if (author.isEmpty()) author = str(it, "username");
                if (author.isEmpty()) {
                    JSONArray aa = it.optJSONArray("authors");
                    if (aa != null) {
                        StringBuilder sb = new StringBuilder();
                        for (int j = 0; j < aa.length(); j++) {
                            String s = aa.optString(j, "");
                            if (!s.isEmpty()) {
                                if (sb.length() > 0) sb.append("、");
                                sb.append(s);
                            }
                        }
                        author = sb.toString();
                    }
                }
                x.author = author;
                x.summary = plainText(str(it, "summary"));
                x.downloads = it.has("downloadRequests") ? it.optLong("downloadRequests", 0) : it.optLong("downloads", 0);
                out.add(x);
            }
            return out;
        }
        String projectType = "shaders".equals(kind) ? "shader" : "resourcepack";
        String facets = urlEncode("[[\"project_type:" + projectType + "\"]]");
        Resp r = get(MODRINTH_API + "/search?facets=" + facets + "&index=downloads&limit=20&offset=0", null);
        if (r.code != 200) throw new Exception("Modrinth 返回 HTTP " + r.code);
        JSONObject v = parseObject(r.text);
        JSONArray hits = v.optJSONArray("hits");
        if (hits == null) throw new Exception("Modrinth 返回格式异常（缺少 hits）");
        List<ResourceItem> out = new ArrayList<ResourceItem>();
        for (int i = 0; i < hits.length(); i++) {
            JSONObject h = hits.optJSONObject(i);
            if (h == null) continue;
            String id = str(h, "project_id");
            if (id.isEmpty()) continue;
            ResourceItem x = new ResourceItem();
            x.key = id;
            x.title = str(h, "title");
            x.author = str(h, "author");
            x.summary = plainText(str(h, "description"));
            x.downloads = h.optLong("downloads", 0);
            out.add(x);
        }
        return out;
    }

    private ResourceDetails fetchDetails(String kind, String key, String fallbackAuthor) throws Exception {
        if ("mods".equals(kind)) {
            Resp pr = get(NCLR_API + "/projects/" + urlEncode(key), null);
            if (pr.code != 200) throw new Exception("读取项目失败（HTTP " + pr.code + "）");
            JSONObject root = parseObject(pr.text);
            JSONObject p = root.optJSONObject("project");
            if (p == null) p = root;
            ResourceDetails d = new ResourceDetails();
            String nm = str(p, "name");
            d.title = nm.isEmpty() ? key : nm;
            String author = str(p, "titleAuthor");
            if (author.isEmpty()) author = str(p, "username");
            if (author.isEmpty()) {
                JSONArray aa = p.optJSONArray("authors");
                if (aa != null) {
                    StringBuilder sb = new StringBuilder();
                    for (int j = 0; j < aa.length(); j++) {
                        String s = aa.optString(j, "");
                        if (!s.isEmpty()) {
                            if (sb.length() > 0) sb.append("、");
                            sb.append(s);
                        }
                    }
                    author = sb.toString();
                }
            }
            d.author = author;
            d.summary = plainText(str(p, "summary"));
            d.description = plainText(str(p, "description"));
            try {
                Resp vr = get(NCLR_API + "/projects/" + urlEncode(key) + "/versions?page=1&limit=50", null);
                if (vr.code == 200) {
                    JSONObject v = parseObject(vr.text);
                    JSONArray items = v.optJSONArray("items");
                    if (items != null) {
                        for (int i = 0; i < items.length() && d.versions.size() < 16; i++) {
                            JSONObject it = items.optJSONObject(i);
                            if (it == null) continue;
                            JSONObject file = it.optJSONObject("file");
                            if (file == null) continue;
                            String raw = str(file, "url");
                            if (raw.isEmpty()) continue;
                            Version ver = new Version();
                            ver.url = raw.startsWith("http://") || raw.startsWith("https://")
                                    ? raw : (raw.startsWith("/") ? NCLR_SITE + raw : NCLR_SITE + "/" + raw);
                            ver.id = str(it, "id");
                            ver.fileName = str(file, "name");
                            ver.size = file.optLong("size", 0);
                            String sha = str(file, "sha256");
                            if (!sha.isEmpty()) ver.sha256 = sha;
                            String version = str(it, "version");
                            String name = str(it, "name");
                            String channel = str(it, "channel");
                            StringBuilder lb = new StringBuilder();
                            if (!name.isEmpty() && !name.equals(version)) {
                                lb.append(name).append(" · ");
                            }
                            if (!version.isEmpty()) lb.append(version);
                            else lb.append(ver.id.length() > 8 ? ver.id.substring(0, 8) : ver.id);
                            if (!channel.isEmpty()) lb.append(" · ").append(channel);
                            if (ver.size > 0) lb.append(" · ").append(fmtSize(ver.size));
                            ver.label = lb.toString();
                            d.versions.add(ver);
                        }
                    }
                }
            } catch (Exception ignored) {
            }
            return d;
        }
        Resp pr = get(MODRINTH_API + "/project/" + urlEncode(key), null);
        if (pr.code != 200) throw new Exception("读取项目失败（HTTP " + pr.code + "）");
        JSONObject p = parseObject(pr.text);
        ResourceDetails d = new ResourceDetails();
        d.title = str(p, "title");
        String author = str(p, "author");
        d.author = author.isEmpty() ? fallbackAuthor : author;
        d.summary = plainText(str(p, "description"));
        d.description = plainText(str(p, "body"));
        Resp vr = get(MODRINTH_API + "/project/" + urlEncode(key) + "/version", null);
        if (vr.code != 200) throw new Exception("读取版本列表失败（HTTP " + vr.code + "）");
        JSONArray arr = new JSONArray(vr.text);
        for (int i = 0; i < arr.length() && d.versions.size() < 16; i++) {
            JSONObject it = arr.optJSONObject(i);
            if (it == null) continue;
            JSONArray files = it.optJSONArray("files");
            if (files == null || files.length() == 0) continue;
            JSONObject file = null;
            for (int j = 0; j < files.length(); j++) {
                JSONObject f = files.optJSONObject(j);
                if (f != null && f.optBoolean("primary", false)) { file = f; break; }
            }
            if (file == null) file = files.optJSONObject(0);
            if (file == null) continue;
            String raw = str(file, "url");
            if (raw.isEmpty()) continue;
            Version ver = new Version();
            ver.id = str(it, "id");
            ver.fileName = str(file, "filename");
            ver.url = raw;
            ver.size = file.optLong("size", 0);
            JSONObject hashes = file.optJSONObject("hashes");
            if (hashes != null) {
                String s1 = str(hashes, "sha1");
                if (!s1.isEmpty()) ver.sha1 = s1;
                String s256 = str(hashes, "sha256");
                if (!s256.isEmpty()) ver.sha256 = s256;
                String s512 = str(hashes, "sha512");
                if (!s512.isEmpty()) ver.sha512 = s512;
            }
            String label = str(it, "name");
            if (label.isEmpty()) label = str(it, "version_number");
            JSONArray gv = it.optJSONArray("game_versions");
            if (gv != null && gv.length() > 0) {
                StringBuilder sb = new StringBuilder();
                int shown = 0;
                for (int j = gv.length() - 1; j >= 0 && shown < 2; j--, shown++) {
                    String s = gv.optString(j, "");
                    if (sb.length() > 0) sb.insert(0, "/");
                    sb.insert(0, s);
                }
                if (sb.length() > 0) label += " · MC " + sb;
            }
            if (ver.size > 0) label += " · " + fmtSize(ver.size);
            ver.label = label;
            d.versions.add(ver);
        }
        return d;
    }

    // ------------------------------------------------------------------
    // Installing resources
    // ------------------------------------------------------------------

    private void installVersion(String kind, String key, Version ver, boolean latest) throws Exception {
        byte[] data = download(ver.url);
        if (data == null || data.length == 0) throw new Exception("下载到的文件为空");
        if (!ver.sha256.isEmpty()) {
            String got = digestHex(data, "SHA-256");
            if (!got.equalsIgnoreCase(ver.sha256)) throw new Exception("SHA-256 校验失败");
        }
        if (!ver.sha1.isEmpty()) {
            String got = digestHex(data, "SHA-1");
            if (!got.equalsIgnoreCase(ver.sha1)) throw new Exception("SHA-1 校验失败");
        }
        if (!ver.sha512.isEmpty()) {
            String got = digestHex(data, "SHA-512");
            if (!got.equalsIgnoreCase(ver.sha512)) throw new Exception("SHA-512 校验失败");
        }
        if ("mods".equals(kind)) {
            File dir = new File(gameDir, "horizon-mods");
            if (!dir.exists() && !dir.mkdirs()) throw new Exception("无法创建模组目录");
            String fallback = safeFileName(key, "mod") + ".hmod";
            String fname = safeFileName(ver.fileName, fallback);
            if (!fname.toLowerCase(Locale.ROOT).endsWith(".hmod")) fname = fallback;
            File tmp = new File(dir, ".nclr-install-" + System.currentTimeMillis() + ".hmod");
            writeFile(tmp, data);
            String modId;
            try {
                modId = readModId(tmp);
            } catch (Exception e) {
                tmp.delete();
                throw new Exception("模组包无效：" + e.getMessage());
            }
            if (modId == null || modId.isEmpty()) {
                tmp.delete();
                throw new Exception("模组包缺少 horizon-mod.toml 中的 id");
            }
            File target = new File(dir, fname);
            // Remove other copies of the same mod (e.g. a previously installed version).
            File[] existing = dir.listFiles();
            if (existing != null) {
                for (File f : existing) {
                    if (!f.isFile() || !f.getName().toLowerCase(Locale.ROOT).endsWith(".hmod")) continue;
                    if (f.getAbsolutePath().equals(target.getAbsolutePath())) continue;
                    String otherId = null;
                    try { otherId = readModId(f); } catch (Exception ignored) {}
                    if (modId.equals(otherId)) f.delete();
                }
            }
            if (target.exists()) target.delete();
            if (!tmp.renameTo(target)) {
                writeFile(target, data);
                tmp.delete();
            }
            enableMod(modId);
        } else {
            String sub = "shaders".equals(kind) ? "shaderpacks" : "resourcepacks";
            File dir = new File(gameDir, sub);
            if (!dir.exists() && !dir.mkdirs()) throw new Exception("无法创建目录：" + sub);
            String fallback = ("shaders".equals(kind) ? "shaderpack.zip" : "resourcepack.zip");
            String fname = safeFileName(ver.fileName, fallback);
            writeFile(new File(dir, fname), data);
        }
    }

    private LinearLayout buildLocalModsSection() {
        File dir = new File(gameDir, "horizon-mods");
        File[] files = dir.isDirectory() ? dir.listFiles() : null;
        List<File> hmods = new ArrayList<File>();
        if (files != null) {
            for (File f : files) {
                if (f.isFile() && f.getName().toLowerCase(Locale.ROOT).endsWith(".hmod")) hmods.add(f);
            }
        }
        java.util.Collections.sort(hmods, new java.util.Comparator<File>() {
            @Override public int compare(File a, File b) {
                return a.getName().compareToIgnoreCase(b.getName());
            }
        });
        List<File> nativeHmods = new ArrayList<File>();
        List<File> javaHmods = new ArrayList<File>();
        for (File f : hmods) {
            if (isConvertedHmod(f)) javaHmods.add(f); else nativeHmods.add(f);
        }
        hmods = new ArrayList<File>();
        hmods.addAll(nativeHmods);
        hmods.addAll(javaHmods);
        final int javaStart = nativeHmods.size();
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams blp = lpMatch(-1);
        blp.bottomMargin = dp(10);
        box.setLayoutParams(blp);
        TextView h = textView("本地模组 · " + hmods.size() + " 个（原生 HMOD " + nativeHmods.size()
                + " · Java 迁移 " + javaHmods.size() + "）", 13f, COL_ACCENT, true);
        LinearLayout.LayoutParams hlp = lpMatch(-1);
        hlp.topMargin = dp(2);
        hlp.bottomMargin = dp(6);
        box.addView(h, hlp);
        if (hmods.isEmpty()) {
            box.addView(textView("还没有安装 .hmod 模组。点击上方按钮导入 Java 模组，或从下方在线列表一键安装。",
                    12f, COL_DIM, false), lpMatch(-1));
            return box;
        }
        for (int fi = 0; fi < hmods.size(); fi++) {
            if (fi == javaStart && !javaHmods.isEmpty()) {
                TextView subHead = textView("Java 迁移的模组（JavaModConverter 转换）", 12f, COL_DIM, true);
                LinearLayout.LayoutParams shlp = lpMatch(-1);
                shlp.topMargin = dp(6);
                shlp.bottomMargin = dp(4);
                box.addView(subHead, shlp);
            }
            final File f = hmods.get(fi);
            final String[] info = readHmodInfo(f);
            final String id = info[0];
            final boolean enabled = !id.isEmpty() && isModEnabled(id);
            LinearLayout row = card();
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(dp(12), dp(9), dp(10), dp(9));
            LinearLayout.LayoutParams rlp = lpMatch(-1);
            rlp.bottomMargin = dp(6);
            row.setLayoutParams(rlp);
            LinearLayout infoCol = new LinearLayout(this);
            infoCol.setOrientation(LinearLayout.VERTICAL);
            String title = info[1].isEmpty() ? info[3] : info[1];
            infoCol.addView(textView(title, 15f, COL_TEXT, true));
            String sub = (id.isEmpty() ? "未识别 ID" : id)
                    + (info[2].isEmpty() ? "" : " · v" + info[2]) + " · " + f.getName();
            infoCol.addView(textView(sub, 11f, COL_DIM, false));
            row.addView(infoCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            final Button toggle = smallButton(enabled ? "已启用" : "已停用", 34, null);
            toggle.setLayoutParams(new LinearLayout.LayoutParams(dp(74), dp(34)));
            if (enabled) {
                toggle.setBackground(bgStroke(0xFF223B2E, 8f, COL_ACCENT, 1f));
                toggle.setTextColor(COL_ACCENT);
            }
            toggle.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (id.isEmpty()) { toast("无法读取模组 ID"); return; }
                    try {
                        boolean next = !isModEnabled(id);
                        setModEnabled(id, next);
                        toggle.setText(next ? "已启用" : "已停用");
                        toggle.setBackground(bgStroke(next ? 0xFF223B2E : COL_BTN, 8f,
                                next ? COL_ACCENT : COL_BTN_STROKE, 1f));
                        toggle.setTextColor(next ? COL_ACCENT : COL_TEXT);
                    } catch (Exception e) {
                        toast("切换模组状态失败：" + e.getMessage());
                    }
                }
            });
            row.addView(toggle);
            box.addView(row);
        }
        return box;
    }

    private boolean isConvertedHmod(File file) {
        ZipFile zip = null;
        try {
            zip = new ZipFile(file);
            ZipEntry entry = zip.getEntry("horizon-mod.toml");
            if (entry == null) return false;
            InputStream in = zip.getInputStream(entry);
            try {
                ByteArrayOutputStream bo = new ByteArrayOutputStream();
                byte[] buf = new byte[4096];
                int n, total = 0;
                while ((n = in.read(buf)) > 0) {
                    total += n;
                    if (total > 262144) break;
                    bo.write(buf, 0, n);
                }
                String toml = new String(bo.toByteArray(), Charset.forName("UTF-8"));
                return toml.contains("Converted from Java mod");
            } finally { in.close(); }
        } catch (Exception ignored) {
            return false;
        } finally {
            if (zip != null) try { zip.close(); } catch (Exception ignored) {}
        }
    }

    /** Returns {id, name, version, fileName}; missing parts are "". */
    private String[] readHmodInfo(File file) {
        String id = "", name = "", ver = "";
        ZipFile zip = null;
        try {
            zip = new ZipFile(file);
            ZipEntry entry = zip.getEntry("horizon-mod.toml");
            if (entry != null) {
                InputStream in = zip.getInputStream(entry);
                try {
                    ByteArrayOutputStream bo = new ByteArrayOutputStream();
                    byte[] buf = new byte[4096];
                    int n, total = 0;
                    while ((n = in.read(buf)) > 0) {
                        total += n;
                        if (total > 262144) break;
                        bo.write(buf, 0, n);
                    }
                    String toml = new String(bo.toByteArray(), Charset.forName("UTF-8"));
                    String head = toml;
                    int sec = toml.indexOf("\n[");
                    if (sec >= 0) head = toml.substring(0, sec);
                    java.util.regex.Matcher m = java.util.regex.Pattern
                            .compile("(?m)^\\s*id\\s*=\\s*\"([^\"]+)\"").matcher(head);
                    if (m.find()) id = m.group(1);
                    m = java.util.regex.Pattern.compile("(?m)^\\s*name\\s*=\\s*\"([^\"]*)\"").matcher(head);
                    if (m.find()) name = m.group(1);
                    m = java.util.regex.Pattern.compile("(?m)^\\s*version\\s*=\\s*\"([^\"]*)\"").matcher(head);
                    if (m.find()) ver = m.group(1);
                } finally { in.close(); }
            }
        } catch (Exception ignored) {
        } finally {
            if (zip != null) try { zip.close(); } catch (Exception ignored) {}
        }
        return new String[]{id, name, ver, file.getName()};
    }

    private boolean isModEnabled(String id) {
        try {
            File list = new File(gameDir, "horizon-mods.txt");
            if (!list.isFile()) return false;
            String text = new String(readAll(new java.io.FileInputStream(list)), Charset.forName("UTF-8"));
            String prefix = "mod." + id + ":";
            for (String line : text.split("\r?\n")) {
                if (line.trim().equals(prefix + "true")) return true;
            }
        } catch (Exception ignored) {}
        return false;
    }

    private void setModEnabled(String id, boolean enabled) throws Exception {
        File list = new File(gameDir, "horizon-mods.txt");
        String text = "";
        if (list.isFile()) {
            text = new String(readAll(new java.io.FileInputStream(list)), Charset.forName("UTF-8"));
        }
        String prefix = "mod." + id + ":";
        StringBuilder out = new StringBuilder();
        boolean found = false;
        for (String line : text.split("\r?\n", -1)) {
            if (line.isEmpty()) continue;
            if (line.trim().startsWith(prefix)) {
                out.append(prefix).append(enabled ? "true" : "false").append('\n');
                found = true;
            } else {
                out.append(line).append('\n');
            }
        }
        if (!found) out.append(prefix).append(enabled ? "true" : "false").append('\n');
        writeFile(list, out.toString().getBytes(Charset.forName("UTF-8")));
    }

    private String readModId(File file) throws Exception {
        ZipFile zip = new ZipFile(file);
        try {
            ZipEntry entry = zip.getEntry("horizon-mod.toml");
            if (entry == null) throw new Exception("缺少 horizon-mod.toml");
            InputStream in = zip.getInputStream(entry);
            ByteArrayOutputStream bo = new ByteArrayOutputStream();
            byte[] buf = new byte[8192];
            int n;
            int total = 0;
            while ((n = in.read(buf)) > 0) {
                total += n;
                if (total > 4 * 1024 * 1024) throw new Exception("horizon-mod.toml 过大");
                bo.write(buf, 0, n);
            }
            in.close();
            String toml = new String(bo.toByteArray(), Charset.forName("UTF-8"));
            // Top-level id = "..." (stop before the first table section).
            String head = toml;
            int sec = toml.indexOf("\n[");
            if (sec >= 0) head = toml.substring(0, sec);
            java.util.regex.Matcher m = java.util.regex.Pattern
                    .compile("(?m)^\\s*id\\s*=\\s*\"([^\"]+)\"").matcher(head);
            if (m.find()) return m.group(1);
            // Fallback: search whole manifest.
            m = java.util.regex.Pattern.compile("(?m)^\\s*id\\s*=\\s*\"([^\"]+)\"").matcher(toml);
            if (m.find()) return m.group(1);
            return "";
        } finally {
            zip.close();
        }
    }

    private void enableMod(String id) throws Exception {
        setModEnabled(id, true);
    }

    private void writeFile(File file, byte[] data) throws Exception {
        File parent = file.getParentFile();
        if (parent != null && !parent.exists()) parent.mkdirs();
        FileOutputStream out = new FileOutputStream(file);
        try {
            out.write(data);
            out.flush();
        } finally {
            out.close();
        }
    }

    private String safeFileName(String name, String fallback) {
        if (name == null) return fallback;
        String n = name.trim();
        int slash = Math.max(n.lastIndexOf('/'), n.lastIndexOf('\\'));
        if (slash >= 0) n = n.substring(slash + 1);
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < n.length(); i++) {
            char c = n.charAt(i);
            if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9')
                    || c == '.' || c == '_' || c == '-' || c == ' ') {
                sb.append(c);
            }
        }
        String out = sb.toString().trim();
        while (out.startsWith(".")) out = out.substring(1);
        if (out.isEmpty()) return fallback;
        if (out.length() > 120) out = out.substring(out.length() - 120);
        return out;
    }

    // ------------------------------------------------------------------
    // HTTP / JSON helpers
    // ------------------------------------------------------------------

    private static class Resp {
        int code;
        String text;
        byte[] bytes;
    }

    private Resp get(String url, String auth) throws Exception {
        return request(url, "GET", null, null, auth, false);
    }

    private Resp postForm(String url, String form) throws Exception {
        return request(url, "POST", form, "application/x-www-form-urlencoded", null, false);
    }

    private Resp postJson(String url, String json, String auth) throws Exception {
        return request(url, "POST", json, "application/json", auth, false);
    }

    private byte[] download(String url) throws Exception {
        Resp r = request(url, "GET", null, null, null, true);
        if (r.code < 200 || r.code >= 300) throw new Exception("下载失败（HTTP " + r.code + "）");
        return r.bytes;
    }

    private Resp request(String urlStr, String method, String body, String contentType,
                         String auth, boolean binary) throws Exception {
        HttpURLConnection conn = null;
        try {
            URL url = new URL(urlStr);
            conn = (HttpURLConnection) url.openConnection();
            conn.setConnectTimeout(15000);
            conn.setReadTimeout(60000);
            conn.setInstanceFollowRedirects(true);
            conn.setRequestMethod(method);
            conn.setRequestProperty("User-Agent", UA);
            conn.setRequestProperty("Accept", "application/json, */*");
            if (auth != null) conn.setRequestProperty("Authorization", auth);
            if (body != null) {
                conn.setDoOutput(true);
                if (contentType != null) conn.setRequestProperty("Content-Type", contentType);
                byte[] out = body.getBytes(Charset.forName("UTF-8"));
                conn.setFixedLengthStreamingMode(out.length);
                OutputStream os = conn.getOutputStream();
                try {
                    os.write(out);
                    os.flush();
                } finally {
                    os.close();
                }
            }
            Resp r = new Resp();
            r.code = conn.getResponseCode();
            InputStream in = r.code >= 200 && r.code < 400 ? conn.getInputStream() : conn.getErrorStream();
            if (in == null) {
                r.text = "";
                r.bytes = new byte[0];
                return r;
            }
            byte[] data = readAll(in);
            in.close();
            r.bytes = data;
            r.text = binary ? "" : new String(data, Charset.forName("UTF-8"));
            return r;
        } catch (Exception e) {
            throw new Exception("网络错误：" + e.getMessage());
        } finally {
            if (conn != null) conn.disconnect();
        }
    }

    private static byte[] readAll(InputStream in) throws Exception {
        ByteArrayOutputStream bo = new ByteArrayOutputStream();
        byte[] buf = new byte[16384];
        int n;
        while ((n = in.read(buf)) > 0) {
            bo.write(buf, 0, n);
        }
        return bo.toByteArray();
    }

    private JSONObject parseObject(String text) {
        try {
            return new JSONObject(text == null ? "" : text);
        } catch (Exception e) {
            return new JSONObject();
        }
    }

    private static String str(JSONObject o, String key) {
        if (o == null) return "";
        Object v = o.opt(key);
        if (v == null || v == JSONObject.NULL) return "";
        return String.valueOf(v);
    }

    private String oauthError(JSONObject v) {
        String err = str(v, "error");
        String desc = str(v, "error_description");
        if (desc.isEmpty()) desc = str(v, "errorMessage");
        if (desc.length() > 180) desc = desc.substring(0, 180);
        if (err.isEmpty()) return desc.isEmpty() ? "未知错误" : desc;
        if (desc.isEmpty()) return err;
        return err + ": " + desc;
    }

    private static String urlEncode(String s) {
        try {
            return URLEncoder.encode(s, "UTF-8").replace("+", "%20");
        } catch (Exception e) {
            return s;
        }
    }

    private String cleanClientId(String s) {
        if (s == null) return "";
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if ((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F') || c == '-') {
                sb.append(c);
            }
        }
        return sb.toString().trim();
    }

    private boolean clientIdLooksValid(String s) {
        if (s.length() != 36) return false;
        int dashes = 0;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '-') dashes++;
            else if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F'))) return false;
        }
        return dashes == 4;
    }

    private static String plainText(String s) {
        if (s == null) return "";
        String out = s.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n");
        out = out.replaceAll("<[^>]+>", "");
        out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
                .replace("&quot;", "\"").replace("&#39;", "'");
        return out.trim();
    }

    private static String fmtSize(long bytes) {
        if (bytes < 1024) return bytes + " B";
        if (bytes < 1024 * 1024) return String.format(Locale.ROOT, "%.1f KB", bytes / 1024.0);
        return String.format(Locale.ROOT, "%.1f MB", bytes / (1024.0 * 1024.0));
    }

    private static String digestHex(byte[] data, String algo) throws Exception {
        MessageDigest md = MessageDigest.getInstance(algo);
        byte[] d = md.digest(data);
        StringBuilder sb = new StringBuilder(d.length * 2);
        for (byte b : d) sb.append(String.format(Locale.ROOT, "%02x", b & 0xFF));
        return sb.toString();
    }

    private static long nowSecs() {
        return System.currentTimeMillis() / 1000L;
    }

    private void copyToClipboard(String text, String label) {
        if (text == null || text.isEmpty()) return;
        ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm != null) {
            cm.setPrimaryClip(ClipData.newPlainText(label, text));
            toast("已复制" + label);
        }
    }

    private void toast(String msg) {
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show();
    }
}








