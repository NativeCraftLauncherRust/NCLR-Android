package top.nclauncher.android;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.DialogInterface;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.text.InputType;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.Charset;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.UUID;

/**
 * Launcher-side editor for NCLR's official touchpad layout. It writes the same
 * files the official iOS shell writes (touchpad.json + keymap.json) so the
 * Android engine's existing touchpad controller picks them up unchanged.
 */
final class TouchLayoutEditor {
    private static final String TOUCHPAD_FILE = "touchpad.json";
    private static final String KEYMAP_FILE = "keymap.json";

    // Official NCLR iOS default world layout (NCLRTouchpad.m).
    private static final String[][] DEFAULTS = {
            {"move",        "移动",     "0.14",  "0.74", "0.48",  "0.48"},
            {"sprint",      "疾跑",     "0.30",  "0.90", "0.16",  "0.16"},
            {"jump",        "跳跃",     "0.86",  "0.78", "0.16",  "0.16"},
            {"sneak",       "潜行",     "0.72",  "0.88", "0.09",  "0.09"},
            {"attack",      "攻击",     "0.86",  "0.61", "0.16",  "0.16"},
            {"use",         "使用",     "0.86",  "0.45", "0.16",  "0.16"},
            {"pause",       "暂停",     "0.42",  "0.05", "0.075", "0.075"},
            {"chat",        "聊天",     "0.46",  "0.05", "0.075", "0.075"},
            {"settings",    "隐藏界面", "0.50",  "0.05", "0.075", "0.075"},
            {"debug",       "调试信息", "0.54",  "0.05", "0.075", "0.075"},
            {"perspective", "切换视角", "0.58",  "0.05", "0.075", "0.075"},
            {"inventory",   "背包",     "0.73",  "0.95", "0.075", "0.075"},
            {"offhand",     "切换副手", "0.80",  "0.96", "0.075", "0.075"},
            {"keyboard",    "键盘",     "0.056", "0.056", "0.075", "0.075"},
            {"shield",      "举盾",     "0.92",  "0.36", "0.12",  "0.12"},
    };

    private static final String[] KEY_CHOICES = {
            "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8",
            "E", "R", "F", "G", "C", "V", "X", "Z", "T", "Q", "B", "H", "M",
            "Tab", "Shift", "Ctrl", "Space", "Enter", "Esc",
            "1", "2", "3", "4", "5", "6", "7", "8", "9",
            "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"
    };

    private static final Set<String> BUILTIN = new HashSet<String>(Arrays.asList(
            "move", "sprint", "jump", "sneak", "attack", "use", "pause", "chat",
            "settings", "debug", "perspective", "inventory", "offhand", "keyboard", "shield"
    ));

    private static final class Btn {
        String id;
        String label;
        String key = "";
        float x, y, w, h;
        float opacity = 1f;
        boolean custom;
    }

    private TouchLayoutEditor() {}

    private static int dp(Activity a, int value) {
        return Math.round(value * a.getResources().getDisplayMetrics().density);
    }

    /** Makes sure an official default layout exists before the first launch. */
    static void ensureDefault(File gameDir) {
        if (gameDir == null) return;
        File f = new File(gameDir, TOUCHPAD_FILE);
        if (f.isFile() && f.length() > 2) {
            try {
                JSONObject root = new JSONObject(readText(f));
                JSONObject layouts = root.optJSONObject("layouts");
                if (layouts != null && layouts.optJSONArray("world") != null
                        && layouts.optJSONArray("world").length() > 0) {
                    return;
                }
            } catch (Exception ignored) {}
        }
        save(gameDir, defaults(), readSensitivity(gameDir));
    }

    static void attach(final Activity activity, LinearLayout col, final File gameDir,
                       final Runnable onChanged) {
        ensureDefault(gameDir);
        final PreviewCanvas canvas = new PreviewCanvas(activity, gameDir, new Runnable() {
            @Override public void run() {
                Toast.makeText(activity, "键位已保存，下次启动游戏生效", Toast.LENGTH_SHORT).show();
                if (onChanged != null) onChanged.run();
            }
        });

        // Header card.
        LinearLayout card = card(activity);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.topMargin = dp(activity, 12);
        col.addView(card, lp);
        card.addView(label(activity, "官方触控板 · 新版键位", 19f, 0xFFFFFFFF, true));
        card.addView(label(activity,
                "与官方 iOS 的触控板一致：左侧移动摇杆，右侧疾跑/跳跃/潜行/攻击/使用，顶部暂停、聊天、隐藏界面、调试信息、切换视角，底部背包/副手/键盘与举盾。",
                12.5f, 0xFFB9C7D6, false));
        TextView tip = label(activity,
                "点按按钮改键/调大小，按住拖动位置；修改写入 touchpad.json 与 keymap.json，不改引擎。",
                12f, 0xFF7EE8BE, true);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tlp.topMargin = dp(activity, 6);
        card.addView(tip, tlp);

        // Preview + controls.
        LinearLayout editorCard = card(activity);
        LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        elp.topMargin = dp(activity, 10);
        col.addView(editorCard, elp);
        editorCard.addView(label(activity, "布局预览（横屏 16:9，可拖动）", 14f, 0xFFFFFFFF, true));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        clp.topMargin = dp(activity, 8);
        editorCard.addView(canvas, clp);

        LinearLayout row = new LinearLayout(activity);
        row.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.topMargin = dp(activity, 10);
        editorCard.addView(row, rlp);

        Button add = new Button(activity);
        add.setText("＋ 添加自定义按键");
        add.setAllCaps(false);
        add.setTextSize(13f);
        add.setTextColor(0xFFFFFFFF);
        add.setBackground(buttonBg(activity, 0xFF2D8C6B));
        add.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                canvas.addCustom();
            }
        });
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(0, dp(activity, 42), 1f);
        alp.rightMargin = dp(activity, 5);
        row.addView(add, alp);

        Button reset = new Button(activity);
        reset.setText("恢复官方默认键位");
        reset.setAllCaps(false);
        reset.setTextSize(13f);
        reset.setTextColor(0xFFFFFFFF);
        reset.setBackground(buttonBg(activity, 0xFF3A4654));
        reset.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                new AlertDialog.Builder(activity)
                        .setTitle("恢复官方默认键位")
                        .setMessage("会移除自定义按键，并把全部按钮恢复到官方 iOS 默认位置与大小。")
                        .setNegativeButton("取消", null)
                        .setPositiveButton("恢复", new DialogInterface.OnClickListener() {
                            @Override public void onClick(DialogInterface d, int which) {
                                canvas.resetDefaults();
                            }
                        }).show();
            }
        });
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(0, dp(activity, 42), 1f);
        blp.leftMargin = dp(activity, 5);
        row.addView(reset, blp);

        // Launch button is repeated here so the touch page still starts the game.
        Button launch = new Button(activity);
        launch.setText("▶  启动游戏");
        launch.setAllCaps(false);
        launch.setTextSize(15f);
        launch.setTextColor(0xFFFFFFFF);
        launch.setBackground(buttonBg(activity, 0xFF278962));
        launch.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                if (activity instanceof LauncherActivity) {
                    ((LauncherActivity) activity).launchGame();
                }
            }
        });
        LinearLayout.LayoutParams launchLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(activity, 48));
        launchLp.topMargin = dp(activity, 12);
        col.addView(launch, launchLp);
    }

    private static LinearLayout card(Activity a) {
        LinearLayout c = new LinearLayout(a);
        c.setOrientation(LinearLayout.VERTICAL);
        c.setPadding(dp(a, 16), dp(a, 14), dp(a, 16), dp(a, 14));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xCC17212B);
        bg.setCornerRadius(dp(a, 18));
        bg.setStroke(Math.max(1, dp(a, 1)), 0x22FFFFFF);
        c.setBackground(bg);
        return c;
    }

    private static GradientDrawable buttonBg(Activity a, int color) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(color);
        g.setCornerRadius(dp(a, 16));
        return g;
    }

    private static TextView label(Activity a, String text, float sizeSp, int color, boolean bold) {
        TextView t = new TextView(a);
        t.setText(text);
        t.setTextSize(sizeSp);
        t.setTextColor(color);
        if (bold) t.setTypeface(t.getTypeface(), android.graphics.Typeface.BOLD);
        t.setLineSpacing(dp(a, 2), 1f);
        return t;
    }

    private static String shortLabel(String id) {
        if ("pause".equals(id)) return "暂停";
        if ("chat".equals(id)) return "聊天";
        if ("settings".equals(id)) return "隐";
        if ("debug".equals(id)) return "F3";
        if ("perspective".equals(id)) return "视角";
        if ("inventory".equals(id)) return "包";
        if ("offhand".equals(id)) return "副";
        if ("keyboard".equals(id)) return "键";
        if ("shield".equals(id)) return "盾";
        return null;
    }

    // ------------------------------------------------------------------
    // Preview canvas
    // ------------------------------------------------------------------

    private static final class PreviewCanvas extends FrameLayout {
        private final Activity activity;
        private final File gameDir;
        private final Runnable onSaved;
        private final List<Btn> buttons = new ArrayList<Btn>();
        private final int slop;

        PreviewCanvas(Activity activity, File gameDir, Runnable onSaved) {
            super(activity);
            this.activity = activity;
            this.gameDir = gameDir;
            this.onSaved = onSaved;
            this.slop = android.view.ViewConfiguration.get(activity).getScaledTouchSlop();
            GradientDrawable bg = new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM,
                    new int[]{0xFF35566B, 0xFF172630});
            bg.setCornerRadius(dp(activity, 14));
            bg.setStroke(Math.max(1, dp(activity, 1)), 0x33FFFFFF);
            setBackground(bg);
            setClipToOutline(true);
            buttons.addAll(load(gameDir));
        }

        void resetDefaults() {
            buttons.clear();
            buttons.addAll(defaults());
            saveToDisk();
            render();
            if (onSaved != null) onSaved.run();
        }

        void addCustom() {
            Btn b = new Btn();
            b.id = "custom-" + UUID.randomUUID().toString();
            b.custom = true;
            b.label = "自定义按键";
            b.key = "R";
            b.x = 0.50f;
            b.y = 0.50f;
            b.w = 0.11f;
            b.h = 0.11f;
            b.opacity = 1f;
            buttons.add(b);
            saveToDisk();
            render();
            openEditor(b);
        }

        @Override
        protected void onSizeChanged(int w, int h, int oldw, int oldh) {
            super.onSizeChanged(w, h, oldw, oldh);
            post(new Runnable() {
                @Override public void run() { render(); }
            });
        }

        @Override
        protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
            int w = MeasureSpec.getSize(widthMeasureSpec);
            if (w <= 0) w = dp(activity, 320);
            int h = Math.min(Math.round(w * 9f / 16f), dp(activity, 280));
            if (h < dp(activity, 150)) h = dp(activity, 150);
            setMeasuredDimension(w, h);
            int childSpecW = MeasureSpec.makeMeasureSpec(w, MeasureSpec.EXACTLY);
            int childSpecH = MeasureSpec.makeMeasureSpec(h, MeasureSpec.EXACTLY);
            measureChildren(childSpecW, childSpecH);
        }

        void render() {
            removeAllViews();
            int W = getWidth();
            int H = getHeight();
            if (W <= 0 || H <= 0) return;
            final float aspect = W / (float) H;
            for (final Btn b : buttons) {
                final TextView v = new TextView(activity);
                String shortName = shortLabel(b.id);
                String text = b.custom ? (b.label.isEmpty() ? b.key : b.label) : (shortName == null ? b.label : shortName);
                v.setText(text);
                v.setTextColor(0xFFFFFFFF);
                v.setGravity(Gravity.CENTER);
                v.setSingleLine(true);
                v.setPadding(1, 0, 1, 0);
                int bw = Math.max(dp(activity, 22), Math.round(b.w * H));
                int bh = Math.max(dp(activity, 22), Math.round(b.h * H));
                v.setTextSize(Math.min(bw, bh) < dp(activity, 46) ? 8.5f : 11.5f);
                v.setTypeface(v.getTypeface(), android.graphics.Typeface.BOLD);
                GradientDrawable g = new GradientDrawable();
                g.setShape(GradientDrawable.RECTANGLE);
                g.setCornerRadius(bw <= bh ? bw / 2f : dp(activity, 10));
                g.setColor(withAlpha(b.custom ? 0xCC2E6786 : 0xCC2A8C6C, b.opacity));
                g.setStroke(Math.max(1, dp(activity, 1)), withAlpha(0xDDF4FFFA, b.opacity));
                v.setBackground(g);
                v.setTag("nclr_no_press");

                FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(bw, bh);
                lp.gravity = Gravity.TOP | Gravity.START;
                lp.leftMargin = Math.round(b.x * W - bw / 2f);
                lp.topMargin = Math.round(b.y * H - bh / 2f);
                addView(v, lp);

                v.setOnTouchListener(new View.OnTouchListener() {
                    float downRawX, downRawY, startTx, startTy;
                    boolean moved;

                    @Override public boolean onTouch(View view, MotionEvent ev) {
                        switch (ev.getActionMasked()) {
                            case MotionEvent.ACTION_DOWN:
                                downRawX = ev.getRawX();
                                downRawY = ev.getRawY();
                                startTx = view.getTranslationX();
                                startTy = view.getTranslationY();
                                moved = false;
                                view.setScaleX(0.95f);
                                view.setScaleY(0.95f);
                                view.setAlpha(0.82f);
                                return true;
                            case MotionEvent.ACTION_MOVE: {
                                float dx = ev.getRawX() - downRawX;
                                float dy = ev.getRawY() - downRawY;
                                if (Math.abs(dx) > slop || Math.abs(dy) > slop) moved = true;
                                if (moved) {
                                    view.setTranslationX(startTx + dx);
                                    view.setTranslationY(startTy + dy);
                                }
                                return true;
                            }
                            case MotionEvent.ACTION_UP:
                            case MotionEvent.ACTION_CANCEL:
                                view.setScaleX(1f);
                                view.setScaleY(1f);
                                view.setAlpha(1f);
                                if (moved) {
                                    float cx = (view.getLeft() + view.getTranslationX() + view.getWidth() / 2f) / W;
                                    float cy = (view.getTop() + view.getTranslationY() + view.getHeight() / 2f) / H;
                                    float halfW = (b.w / aspect) / 2f;
                                    float halfH = b.h / 2f;
                                    b.x = clamp(cx, Math.min(0.5f, Math.max(0.025f, halfW)),
                                            Math.max(0.5f, Math.min(0.975f, 1f - halfW)));
                                    b.y = clamp(cy, Math.min(0.5f, Math.max(0.025f, halfH)),
                                            Math.max(0.5f, Math.min(0.975f, 1f - halfH)));
                                    saveToDisk();
                                    post(new Runnable() {
                                        @Override public void run() { render(); }
                                    });
                                    if (onSaved != null) onSaved.run();
                                } else {
                                    openEditor(b);
                                }
                                return true;
                        }
                        return false;
                    }
                });
            }
        }

        private void saveToDisk() {
            TouchLayoutEditor.save(gameDir, buttons, readSensitivity(gameDir));
        }

        private void openEditor(final Btn b) {
            final LinearLayout form = new LinearLayout(activity);
            form.setOrientation(LinearLayout.VERTICAL);
            int pad = dp(activity, 18);
            form.setPadding(pad, dp(activity, 6), pad, 0);

            String title = b.custom ? ("自定义按键 · " + (b.label.isEmpty() ? b.key : b.label)) : (b.label + "（内置动作）");
            form.addView(label(activity, title, 18f, 0xFFFFFFFF, true));
            form.addView(label(activity,
                    b.custom ? "按键会发送到游戏；按住按钮拖动可调整位置。"
                            : "内置动作的键位行为由官方触控板决定，可改位置、大小、透明度或移除。",
                    12f, 0xFFB9C7D6, false));

            final EditText caption = new EditText(activity);
            final Button keyBtn = new Button(activity);
            final String[] selectedKey = {b.key};
            if (b.custom) {
                LinearLayout.LayoutParams klp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                klp.topMargin = dp(activity, 10);
                keyBtn.setText("按键：" + b.key + "（点击更换）");
                keyBtn.setAllCaps(false);
                keyBtn.setTextSize(14f);
                keyBtn.setTextColor(0xFFFFFFFF);
                keyBtn.setBackground(buttonBg(activity, 0xFF2E6786));
                keyBtn.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        int checked = 0;
                        for (int i = 0; i < KEY_CHOICES.length; i++) {
                            if (KEY_CHOICES[i].equalsIgnoreCase(selectedKey[0])) { checked = i; break; }
                        }
                        AlertDialog.Builder kb = new AlertDialog.Builder(activity);
                        kb.setTitle("选择要发送的按键");
                        kb.setSingleChoiceItems(KEY_CHOICES, checked, new DialogInterface.OnClickListener() {
                            @Override public void onClick(DialogInterface d, int which) {
                                selectedKey[0] = KEY_CHOICES[which];
                                keyBtn.setText("按键：" + selectedKey[0] + "（点击更换）");
                                d.dismiss();
                            }
                        });
                        kb.setNegativeButton("取消", null);
                        kb.show();
                    }
                });
                form.addView(keyBtn, klp);

                form.addView(label(activity, "按钮名称（最多 12 个字）", 12f, 0xFFB9C7D6, false));
                caption.setText(b.label);
                caption.setHint("例如：背包 / 切换视角 / 快捷键");
                caption.setTextSize(14f);
                caption.setTextColor(0xFFFFFFFF);
                caption.setHintTextColor(0xFF8899A8);
                caption.setSingleLine(true);
                caption.setInputType(InputType.TYPE_CLASS_TEXT);
                caption.setSelection(caption.getText().length());
                form.addView(caption, new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            }

            final int sizeMin = 5, sizeMax = 55;
            form.addView(label(activity, "按钮大小", 13f, 0xFFFFFFFF, true));
            final SeekBar sizeBar = new SeekBar(activity);
            sizeBar.setMax(sizeMax - sizeMin);
            int sizeVal = Math.round(clamp(Math.max(b.w, b.h), 0.05f, 0.55f) * 100f);
            sizeBar.setProgress(sizeVal - sizeMin);
            tintBar(sizeBar);
            final TextView sizeValView = label(activity, sizeVal + "%", 12f, 0xFF7EE8BE, true);
            form.addView(sizeBar);
            form.addView(sizeValView);

            form.addView(label(activity, "透明度", 13f, 0xFFFFFFFF, true));
            final SeekBar opBar = new SeekBar(activity);
            opBar.setMax(85);
            opBar.setProgress(Math.round((clamp(b.opacity, 0.15f, 1f) - 0.15f) * 100f));
            tintBar(opBar);
            final TextView opValView = label(activity, Math.round(b.opacity * 100f) + "%", 12f, 0xFF7EE8BE, true);
            form.addView(opBar);
            form.addView(opValView);

            sizeBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
                @Override public void onProgressChanged(SeekBar seekBar, int progress, boolean fromUser) {
                    sizeValView.setText((progress + sizeMin) + "%");
                }
                @Override public void onStartTrackingTouch(SeekBar seekBar) {}
                @Override public void onStopTrackingTouch(SeekBar seekBar) {}
            });
            opBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
                @Override public void onProgressChanged(SeekBar seekBar, int progress, boolean fromUser) {
                    opValView.setText((15 + progress) + "%");
                }
                @Override public void onStartTrackingTouch(SeekBar seekBar) {}
                @Override public void onStopTrackingTouch(SeekBar seekBar) {}
            });

            ScrollView scroll = new ScrollView(activity);
            scroll.addView(form);
            AlertDialog.Builder builder = new AlertDialog.Builder(activity);
            builder.setView(scroll);
            builder.setPositiveButton("保存", new DialogInterface.OnClickListener() {
                @Override public void onClick(DialogInterface d, int which) {
                    float size = (sizeBar.getProgress() + sizeMin) / 100f;
                    if ("move".equals(b.id)) size = Math.max(0.24f, Math.min(0.55f, size));
                    b.w = size;
                    b.h = size;
                    b.opacity = (15 + opBar.getProgress()) / 100f;
                    if (b.custom) {
                        b.key = selectedKey[0];
                        String cap = caption.getText().toString().trim();
                        if (cap.length() > 12) cap = cap.substring(0, 12);
                        b.label = cap.isEmpty() ? b.key : cap;
                    }
                    saveToDisk();
                    render();
                    if (onSaved != null) onSaved.run();
                }
            });
            builder.setNeutralButton("移除", new DialogInterface.OnClickListener() {
                @Override public void onClick(DialogInterface d, int which) {
                    buttons.remove(b);
                    saveToDisk();
                    render();
                    if (onSaved != null) onSaved.run();
                }
            });
            builder.setNegativeButton("取消", null);
            builder.show();
        }

        private void tintBar(SeekBar bar) {
            int color = 0xFF6FE0B4;
            bar.setProgressTintList(ColorStateList.valueOf(color));
            bar.setThumbTintList(ColorStateList.valueOf(color));
        }
    }

    private static int withAlpha(int color, float opacity) {
        int a = Math.round(Color.alpha(color) * clamp(opacity, 0f, 1f));
        return (a << 24) | (color & 0x00FFFFFF);
    }

    private static float clamp(float v, float lo, float hi) {
        return v < lo ? lo : (v > hi ? hi : v);
    }

    // ------------------------------------------------------------------
    // Model + files
    // ------------------------------------------------------------------

    private static List<Btn> defaults() {
        List<Btn> out = new ArrayList<Btn>();
        for (String[] d : DEFAULTS) {
            Btn b = new Btn();
            b.id = d[0];
            b.label = d[1];
            b.x = Float.parseFloat(d[2]);
            b.y = Float.parseFloat(d[3]);
            b.w = Float.parseFloat(d[4]);
            b.h = Float.parseFloat(d[5]);
            b.opacity = 1f;
            out.add(b);
        }
        return out;
    }

    private static List<Btn> load(File gameDir) {
        List<Btn> out = new ArrayList<Btn>();
        File f = new File(gameDir, TOUCHPAD_FILE);
        if (!f.isFile()) return defaults();
        try {
            JSONObject root = new JSONObject(readText(f));
            JSONObject layouts = root.optJSONObject("layouts");
            JSONArray world = layouts == null ? null : layouts.optJSONArray("world");
            if (world == null) return defaults();
            for (int i = 0; i < world.length(); i++) {
                JSONObject o = world.optJSONObject(i);
                if (o == null) continue;
                String id = o.optString("id", "");
                if (id.isEmpty() || "escape".equals(id)) continue;
                Btn b = new Btn();
                b.id = id;
                b.x = (float) o.optDouble("x", 0.5);
                b.y = (float) o.optDouble("y", 0.5);
                b.w = (float) o.optDouble("width", 0.1);
                b.h = (float) o.optDouble("height", b.w);
                b.opacity = (float) clamp((float) o.optDouble("opacity", 1.0), 0.15f, 1f);
                if (BUILTIN.contains(id)) {
                    b.custom = false;
                    b.label = builtinLabel(id);
                    if (b.label == null) b.label = id;
                } else if (id.startsWith("custom-") && o.has("key")) {
                    b.custom = true;
                    b.key = o.optString("key", "R");
                    b.label = o.optString("label", b.key);
                } else {
                    continue;
                }
                out.add(b);
            }
            if (out.isEmpty()) return defaults();
            return out;
        } catch (Exception e) {
            return defaults();
        }
    }

    private static String builtinLabel(String id) {
        for (String[] d : DEFAULTS) {
            if (d[0].equals(id)) return d[1];
        }
        return null;
    }

    private static float readSensitivity(File gameDir) {
        File f = new File(gameDir, KEYMAP_FILE);
        if (!f.isFile()) return 1.0f;
        try {
            JSONObject o = new JSONObject(readText(f));
            return (float) clamp((float) o.optDouble("sensitivity", 1.0), 0.5f, 10f);
        } catch (Exception e) {
            return 1.0f;
        }
    }

    private static void save(File gameDir, List<Btn> buttons, float sensitivity) {
        if (gameDir == null) return;
        try {
            if (!gameDir.isDirectory()) gameDir.mkdirs();

            JSONObject root = new JSONObject();
            root.put("version", 1);
            root.put("buttonModesVersion", 1);
            root.put("movement", "joystick");
            root.put("interaction", "crosshair");
            root.put("joystickSprint", false);
            root.put("sensitivity", sensitivity);
            JSONObject opacities = new JSONObject();
            opacities.put("world", 1.0);
            opacities.put("inventory", 1.0);
            opacities.put("pause", 1.0);
            opacities.put("chat", 1.0);
            root.put("opacities", opacities);

            JSONObject layouts = new JSONObject();
            JSONArray world = new JSONArray();
            for (Btn b : buttons) {
                JSONObject o = new JSONObject();
                o.put("id", b.id);
                o.put("x", round4(b.x));
                o.put("y", round4(b.y));
                o.put("width", round4(b.w));
                o.put("height", round4(b.h));
                o.put("opacity", round4(b.opacity));
                if (b.custom) {
                    o.put("key", b.key);
                    o.put("label", b.label);
                }
                world.put(o);
            }
            layouts.put("world", world);
            JSONObject menu = new JSONObject();
            menu.put("id", "escape");
            menu.put("x", 0.958573);
            menu.put("y", 0.073784);
            menu.put("width", 0.088119);
            menu.put("height", 0.090996);
            menu.put("opacity", 1.0);
            layouts.put("inventory", new JSONArray().put(menu));
            layouts.put("pause", new JSONArray().put(new JSONObject(menu.toString())));
            root.put("layouts", layouts);
            writeAtomic(new File(gameDir, TOUCHPAD_FILE), root.toString(2));

            // Keep a keymap.json snapshot too: the engine reads sensitivity /
            // keymap-compatible fallbacks from it, and it is the file the iOS
            // launcher uses for the same touch settings.
            JSONObject keymap = new JSONObject();
            keymap.put("experimentalPixelTouch", true);
            keymap.put("touchMode", "crosshair");
            keymap.put("buttonSize", 1.0);
            keymap.put("sensitivity", sensitivity);
            JSONObject layout = new JSONObject();
            JSONObject bindings = new JSONObject();
            JSONObject labels = new JSONObject();
            JSONArray deleted = new JSONArray();
            Set<String> presentBuiltin = new HashSet<String>();
            for (Btn b : buttons) {
                JSONObject o = new JSONObject();
                o.put("x", round4(b.x));
                o.put("y", round4(b.y));
                o.put("size", round4(b.h));
                o.put("width", round4(b.w));
                layout.put(b.id, o);
                if (b.custom) {
                    bindings.put(b.id, b.key);
                    labels.put(b.id, b.label);
                } else {
                    presentBuiltin.add(b.id);
                }
            }
            for (String id : BUILTIN) {
                if (!presentBuiltin.contains(id)) deleted.put(id);
            }
            keymap.put("layout", layout);
            keymap.put("bindings", bindings);
            keymap.put("labels", labels);
            keymap.put("deletedKeys", deleted);
            writeAtomic(new File(gameDir, KEYMAP_FILE), keymap.toString(2));
        } catch (Exception e) {
            android.util.Log.w("NCLR-Launcher", "save touch layout failed", e);
        }
    }

    private static double round4(float v) {
        return Math.round(v * 10000.0) / 10000.0;
    }

    private static String readText(File f) throws Exception {
        java.io.FileInputStream in = new java.io.FileInputStream(f);
        try {
            java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            return new String(out.toByteArray(), Charset.forName("UTF-8"));
        } finally {
            try { in.close(); } catch (Exception ignored) {}
        }
    }

    private static void writeAtomic(File target, String text) throws Exception {
        File tmp = new File(target.getParentFile(), target.getName() + ".tmp");
        FileOutputStream out = new FileOutputStream(tmp);
        try {
            out.write(text.getBytes(Charset.forName("UTF-8")));
            out.flush();
        } finally {
            out.close();
        }
        if (target.exists() && !target.delete()) {
            // Fall through: on Android/Linux rename replaces atomically anyway.
        }
        if (!tmp.renameTo(target)) {
            FileOutputStream direct = new FileOutputStream(target);
            try {
                direct.write(text.getBytes(Charset.forName("UTF-8")));
                direct.flush();
            } finally {
                direct.close();
            }
            tmp.delete();
        }
    }
}