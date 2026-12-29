package top.nclauncher.android;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RadialGradient;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Shader;
import android.view.MotionEvent;
import android.view.View;
import android.view.animation.DecelerateInterpolator;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.List;

/**
 * A small orthographic Minecraft player renderer for the launcher home page.
 * It draws the real 64x64 account skin (same cuboid model and 3/4 view as the
 * iOS / official NCLR home player), plants the feet on the grassy island of
 * home_bg.jpg, adds a tight contact shadow and lets foreground grass overlap
 * the soles, so the character belongs to the island instead of being a cutout
 * pasted on top of it.
 */
final class SkinModelView extends View {
    private static final float DEFAULT_YAW = 25f;

    private final Paint skinPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint shadePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint shadowPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint occluderPaint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
    private final Matrix shaderMatrix = new Matrix();
    private final float[] srcPts = new float[8];
    private final float[] dstPts = new float[8];
    private final Path facePath = new Path();

    private Bitmap skin;
    private BitmapShader skinShader;
    private final Bitmap background;
    private final float bgScale;

    private float yaw = DEFAULT_YAW;
    private float lastTouchX;
    private boolean dragging;
    private ValueAnimator settle;

    // Keeps colours in the same family as the rest of the launcher.
    private static final float[] LIGHT = normalize(-0.42f, 0.68f, 0.60f);

    SkinModelView(Context context, Bitmap defaultSkin, Bitmap background, float bgScale) {
        super(context);
        this.background = background;
        this.bgScale = bgScale > 0.1f ? bgScale : 1f;
        setBackgroundColor(Color.TRANSPARENT);
        setClickable(true);
        setSkin(defaultSkin);
        shadowPaint.setShader(new RadialGradient(0f, 0f, 1f,
                new int[]{0x59000000, 0x30000000, 0x00000000},
                new float[]{0f, 0.58f, 1f}, Shader.TileMode.CLAMP));
        occluderPaint.setFilterBitmap(true);
        occluderPaint.setDither(true);
    }

    void setSkin(Bitmap bitmap) {
        if (bitmap == null) return;
        if (bitmap.getWidth() < 64 || bitmap.getHeight() < 32) return;
        if (bitmap.getWidth() != 64 || bitmap.getHeight() != 64) {
            Bitmap fixed = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888);
            Canvas cc = new Canvas(fixed);
            if (bitmap.getWidth() == 64 && bitmap.getHeight() == 32) {
                cc.drawBitmap(bitmap, 0, 0, null);
                // Pre-1.8 skins only hold the right limbs: mirror them for the left.
                cc.drawBitmap(bitmap, new Rect(0, 16, 16, 32), new Rect(16, 48, 32, 64), null);
                cc.drawBitmap(bitmap, new Rect(40, 16, 56, 32), new Rect(32, 48, 48, 64), null);
                skin = fixed;
            } else {
                skin = Bitmap.createScaledBitmap(bitmap, 64, 64, false);
            }
        } else {
            skin = bitmap;
        }
        skinShader = new BitmapShader(skin, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP);
        skinPaint.setShader(skinShader);
        invalidate();
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                if (settle != null) settle.cancel();
                lastTouchX = event.getX();
                dragging = false;
                return true;
            case MotionEvent.ACTION_MOVE: {
                float dx = event.getX() - lastTouchX;
                lastTouchX = event.getX();
                if (Math.abs(dx) > 0.01f) {
                    yaw += dx * 0.45f;
                    if (yaw > 78f) yaw = 78f;
                    if (yaw < -78f) yaw = -78f;
                    dragging = true;
                    invalidate();
                }
                return true;
            }
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_CANCEL:
                if (dragging) settleBack();
                else performClick();
                return true;
        }
        return super.onTouchEvent(event);
    }

    @Override
    public boolean performClick() {
        super.performClick();
        return true;
    }

    private void settleBack() {
        if (settle != null) settle.cancel();
        settle = ValueAnimator.ofFloat(yaw, DEFAULT_YAW);
        settle.setDuration(420);
        settle.setInterpolator(new DecelerateInterpolator());
        settle.addUpdateListener(new ValueAnimator.AnimatorUpdateListener() {
            @Override public void onAnimationUpdate(ValueAnimator animation) {
                yaw = (Float) animation.getAnimatedValue();
                invalidate();
            }
        });
        settle.start();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        if (skin == null) return;

        final float unit = 10f * bgScale;          // screen px for one Minecraft model pixel
        final float baseline = getHeight() - 16f * bgScale; // feet sit on bg coordinate y=758
        final float centerX = getWidth() * 0.5f;

        // Tight contact shadow directly under both soles.
        canvas.save();
        canvas.translate(centerX + unit * 0.8f, baseline + unit * 0.2f);
        canvas.scale(unit * 4.6f, unit * 1.25f);
        canvas.drawCircle(0f, 0f, 1f, shadowPaint);
        canvas.restore();

        final double rad = Math.toRadians(yaw);
        final float cy = (float) Math.cos(rad);
        final float sy = (float) Math.sin(rad);

        List<Face> faces = new ArrayList<Face>();
        // Head (base + hat layer).
        addBox(faces, -4, 4, 24, 32, -4, 4, new int[][]{
                {8, 8, 8, 8}, {24, 8, 8, 8}, {0, 8, 8, 8}, {16, 8, 8, 8},
                {8, 0, 8, 8}, {16, 0, 8, 8}
        }, false);
        addBox(faces, -4.45f, 4.45f, 23.55f, 32.45f, -4.45f, 4.45f, new int[][]{
                {40, 8, 8, 8}, {56, 8, 8, 8}, {32, 8, 8, 8}, {48, 8, 8, 8},
                {40, 0, 8, 8}, {48, 0, 8, 8}
        }, true);
        // Body.
        addBox(faces, -4, 4, 12, 24, -2, 2, new int[][]{
                {20, 20, 8, 12}, {32, 20, 8, 12}, {16, 20, 4, 12}, {28, 20, 4, 12},
                {20, 16, 8, 4}, {28, 16, 8, 4}
        }, false);
        // Character's right arm (-X) and left arm (+X).
        addBox(faces, -8, -4, 12, 24, -2, 2, new int[][]{
                {44, 20, 4, 12}, {52, 20, 4, 12}, {40, 20, 4, 12}, {48, 20, 4, 12},
                {44, 16, 4, 4}, {48, 16, 4, 4}
        }, false);
        addBox(faces, 4, 8, 12, 24, -2, 2, new int[][]{
                {36, 52, 4, 12}, {44, 52, 4, 12}, {32, 52, 4, 12}, {40, 52, 4, 12},
                {36, 48, 4, 4}, {40, 48, 4, 4}
        }, false);
        // Legs.
        addBox(faces, -4, 0, 0, 12, -2, 2, new int[][]{
                {4, 20, 4, 12}, {12, 20, 4, 12}, {0, 20, 4, 12}, {8, 20, 4, 12},
                {4, 16, 4, 4}, {8, 16, 4, 4}
        }, false);
        addBox(faces, 0, 4, 0, 12, -2, 2, new int[][]{
                {20, 52, 4, 12}, {28, 52, 4, 12}, {16, 52, 4, 12}, {24, 52, 4, 12},
                {20, 48, 4, 4}, {24, 48, 4, 4}
        }, false);

        // Project every face once, cull back faces, then paint far-to-near.
        List<Face> drawList = new ArrayList<Face>();
        for (Face f : faces) {
            float nx = f.nx * cy - f.nz * sy;
            float nz = f.nx * sy + f.nz * cy;
            if (nz <= 0.015f) continue;
            f.depth = 0f;
            for (int i = 0; i < 4; i++) {
                float x = f.vx[i];
                float z = f.vz[i];
                float rx = x * cy - z * sy;
                float rz = x * sy + z * cy;
                f.sx[i] = centerX + rx * unit;
                f.sy[i] = baseline - f.vy[i] * unit;
                f.depth += rz;
            }
            f.depth *= 0.25f;
            f.nxRot = nx;
            f.nyRot = f.ny;
            f.nzRot = nz;
            drawList.add(f);
        }
        Collections.sort(drawList, new Comparator<Face>() {
            @Override public int compare(Face a, Face b) {
                return Float.compare(a.depth, b.depth);
            }
        });

        for (Face f : drawList) {
            float dot = f.nxRot * LIGHT[0] + f.nyRot * LIGHT[1] + f.nzRot * LIGHT[2];
            float bright = 0.58f + 0.42f * Math.max(0f, dot);
            if (f.overlay) bright = 1f;

            facePath.reset();
            facePath.moveTo(f.sx[0], f.sy[0]);
            facePath.lineTo(f.sx[1], f.sy[1]);
            facePath.lineTo(f.sx[2], f.sy[2]);
            facePath.lineTo(f.sx[3], f.sy[3]);
            facePath.close();

            srcPts[0] = f.u;
            srcPts[1] = f.v;
            srcPts[2] = f.u + f.uw;
            srcPts[3] = f.v;
            srcPts[4] = f.u + f.uw;
            srcPts[5] = f.v + f.uh;
            srcPts[6] = f.u;
            srcPts[7] = f.v + f.uh;
            dstPts[0] = f.sx[0]; dstPts[1] = f.sy[0];
            dstPts[2] = f.sx[1]; dstPts[3] = f.sy[1];
            dstPts[4] = f.sx[2]; dstPts[5] = f.sy[2];
            dstPts[6] = f.sx[3]; dstPts[7] = f.sy[3];
            shaderMatrix.setPolyToPoly(srcPts, 0, dstPts, 0, 4);
            skinShader.setLocalMatrix(shaderMatrix);
            skinPaint.setAlpha(255);
            canvas.drawPath(facePath, skinPaint);

            if (!f.overlay) {
                int a = Math.round((1f - bright) * 255f);
                if (a > 0) {
                    shadePaint.setColor(Color.argb(a, 0, 0, 0));
                    canvas.drawPath(facePath, shadePaint);
                }
            }
        }

        // Let the original foreground grass from the background plate overlap
        // the lowest pixels of the feet. This is a real occlusion from the same
        // image, not a separate sprite, so the soles sit inside the lawn.
        if (background != null && baseline > 0) {
            int srcLeft = 832 - 56;
            int srcTop = 758 - 2;
            int srcRight = 832 + 56;
            int srcBottom = 758 + 10;
            if (srcLeft >= 0 && srcTop >= 0 && srcRight <= background.getWidth()
                    && srcBottom <= background.getHeight()) {
                Rect src = new Rect(srcLeft, srcTop, srcRight, srcBottom);
                RectF dst = new RectF(centerX - 56f * bgScale, baseline - 2f * bgScale,
                        centerX + 56f * bgScale, baseline + 10f * bgScale);
                canvas.drawBitmap(background, src, dst, occluderPaint);
            }
        }
    }

    private static float[] normalize(float x, float y, float z) {
        float len = (float) Math.sqrt(x * x + y * y + z * z);
        return new float[]{x / len, y / len, z / len};
    }

    private static final class Face {
        final float[] vx = new float[4];
        final float[] vy = new float[4];
        final float[] vz = new float[4];
        final float[] sx = new float[4];
        final float[] sy = new float[4];
        final float nx, ny, nz;
        final float u, v, uw, uh;
        final boolean overlay;
        float depth;
        float nxRot, nyRot, nzRot;

        Face(float nx, float ny, float nz, float u, float v, float uw, float uh, boolean overlay) {
            this.nx = nx; this.ny = ny; this.nz = nz;
            this.u = u; this.v = v; this.uw = uw; this.uh = uh;
            this.overlay = overlay;
        }

        void set(int i, float x, float y, float z) {
            vx[i] = x; vy[i] = y; vz[i] = z;
        }
    }

    /**
     * uvs order: +Z front, -Z back, -X right side, +X left side, +Y top, -Y bottom.
     * Vertices are ordered top-left, top-right, bottom-right, bottom-left as seen
     * from outside the cube so the texture rect maps upright.
     */
    private static void addBox(List<Face> out, float x0, float x1, float y0, float y1,
                               float z0, float z1, int[][] uvs, boolean overlay) {
        // front (+Z)
        Face front = face(0, 0, 1, uvs[0], overlay);
        front.set(0, x0, y1, z1); front.set(1, x1, y1, z1);
        front.set(2, x1, y0, z1); front.set(3, x0, y0, z1);
        out.add(front);
        // back (-Z)
        Face back = face(0, 0, -1, uvs[1], overlay);
        back.set(0, x1, y1, z0); back.set(1, x0, y1, z0);
        back.set(2, x0, y0, z0); back.set(3, x1, y0, z0);
        out.add(back);
        // right side (-X)
        Face right = face(-1, 0, 0, uvs[2], overlay);
        right.set(0, x0, y1, z0); right.set(1, x0, y1, z1);
        right.set(2, x0, y0, z1); right.set(3, x0, y0, z0);
        out.add(right);
        // left side (+X)
        Face left = face(1, 0, 0, uvs[3], overlay);
        left.set(0, x1, y1, z1); left.set(1, x1, y1, z0);
        left.set(2, x1, y0, z0); left.set(3, x1, y0, z1);
        out.add(left);
        // top (+Y)
        Face top = face(0, 1, 0, uvs[4], overlay);
        top.set(0, x0, y1, z0); top.set(1, x1, y1, z0);
        top.set(2, x1, y1, z1); top.set(3, x0, y1, z1);
        out.add(top);
        // bottom (-Y)
        Face bottom = face(0, -1, 0, uvs[5], overlay);
        bottom.set(0, x0, y0, z1); bottom.set(1, x1, y0, z1);
        bottom.set(2, x1, y0, z0); bottom.set(3, x0, y0, z0);
        out.add(bottom);
    }

    private static Face face(float nx, float ny, float nz, int[] uv, boolean overlay) {
        return new Face(nx, ny, nz, uv[0], uv[1], uv[2], uv[3], overlay);
    }
}