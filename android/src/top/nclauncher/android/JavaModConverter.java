package top.nclauncher.android;

import android.graphics.BitmapFactory;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.nio.charset.Charset;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipOutputStream;

/**
 * Converts the data-only part of a Java Fabric/Quilt/Forge/NeoForge mod jar
 * into a Horizon content mod (.hmod): blocks, items, recipes, loot tables,
 * tags, models, textures and language files.
 *
 * Java code behaviour is intentionally not executed or translated; the tool
 * extracts the content assets/data and builds declarations on vanilla
 * templates so the content can be loaded by Horizon's data-driven registry.
 */
public final class JavaModConverter {
    private static final Charset UTF8 = Charset.forName("UTF-8");
    private static final int MAX_WARNINGS = 12;

    public static class Result {
        public String id = "";
        public String name = "";
        public String version = "";
        public String namespace = "";
        public int blocks;
        public int items;
        public int recipes;
        public int textures;
        public int models;
        public int lootTables;
        public int tags;
        public int skippedRecipes;
        public int skippedLoot;
        public final List<String> warnings = new ArrayList<String>();
        public File outFile;
        public File rustProjectFile;
        public String loader = "";
        public String license = "";
        public int classes;
        public int mixins;

        public String summary() {
            StringBuilder sb = new StringBuilder();
            sb.append("模组：").append(name).append(" ").append(version).append("\n");
            sb.append("ID：").append(id).append("\n");
            sb.append("已转换：方块 ").append(blocks).append(" · 物品 ").append(items)
                    .append(" · 配方 ").append(recipes).append(" · 战利品表 ").append(lootTables)
                    .append(" · 标签 ").append(tags).append("\n");
            sb.append("资源：材质 ").append(textures).append(" · 模型 ").append(models).append("\n");
            if (skippedRecipes > 0 || skippedLoot > 0 || !warnings.isEmpty()) {
                sb.append("跳过：配方 ").append(skippedRecipes).append(" · 战利品表 ").append(skippedLoot).append("\n");
            }
            if (!warnings.isEmpty()) {
                sb.append("\n提示：\n");
                for (int i = 0; i < warnings.size() && i < MAX_WARNINGS; i++) {
                    sb.append("· ").append(warnings.get(i)).append("\n");
                }
            }
            if (rustProjectFile != null) {
                sb.append("\nRust 工程已生成：").append(rustProjectFile.getName())
                        .append("（位于游戏目录 migrations/ 下，可用 cargo horizon-mod 编译）。");
            }
            sb.append("\n仅自动迁移数据内容（方块/物品/配方/材质），Java 行为（GUI、实体 AI、网络包等）需在 Rust 工程的 src/lib.rs 中补写。");
            return sb.toString();
        }
    }

    private static class Meta {
        String id = "";
        String name = "";
        String version = "";
        String description = "";
        List<String> authors = new ArrayList<String>();
        String license = "";
        String icon = "";
        String source = "";
        String loader = "";
        List<String> deps = new ArrayList<String>();
        int mixins;
    }

    private static class PendingRecipe {
        String path;
        String text;
    }

    private static class PendingLoot {
        String path;
        String text;
    }

    private static class PendingTag {
        String path;
        String text;
    }

    private JavaModConverter() {}

    public static Result convert(File jarFile, File modsDir) throws Exception {
        if (!modsDir.exists() && !modsDir.mkdirs()) throw new Exception("无法创建模组目录");
        Result r = new Result();
        ZipFile zip = new ZipFile(jarFile);
        try {
            List<String> names = new ArrayList<String>();
            Enumeration<? extends ZipEntry> en = zip.entries();
            while (en.hasMoreElements()) {
                ZipEntry e = en.nextElement();
                if (e.isDirectory()) continue;
                String n = e.getName().replace('\\', '/');
                if (n.startsWith("/") || n.contains("..")) continue;
                names.add(n);
            }

            Meta meta = readMeta(zip);
            r.name = meta.name.isEmpty() ? stripExt(jarFile.getName()) : meta.name;
            r.version = meta.version.isEmpty() ? "1.0.0" : meta.version;

            // Find namespaces this jar actually ships.
            Set<String> allNs = new TreeSet<String>();
            for (String n : names) {
                if (n.startsWith("assets/") && n.split("/").length >= 3) {
                    String ns = n.split("/")[1];
                    if (!"minecraft".equals(ns)) allNs.add(ns);
                } else if (n.startsWith("data/") && n.split("/").length >= 3) {
                    String ns = n.split("/")[1];
                    if (!"minecraft".equals(ns)) allNs.add(ns);
                }
            }
            String metaNs = sanitizeNs(meta.id);
            String primaryNs = "";
            if (!metaNs.isEmpty() && allNs.contains(metaNs)) primaryNs = metaNs;
            if (primaryNs.isEmpty()) {
                for (String ns : allNs) {
                    if (!ns.contains("-")) { primaryNs = ns; break; }
                }
            }
            if (primaryNs.isEmpty() && !allNs.isEmpty()) primaryNs = allNs.iterator().next();
            if (primaryNs.isEmpty() && !metaNs.isEmpty()) primaryNs = metaNs;
            if (primaryNs.isEmpty()) throw new Exception("未找到 assets/<modid> 或 data/<modid>，不是可迁移的内容模组");

            String safeId = sanitizeModId(meta.id.isEmpty() ? primaryNs : meta.id);
            if (safeId.isEmpty()) safeId = "java_mod";
            r.id = safeId;
            r.namespace = primaryNs;

            Set<String> ownedNs = new LinkedHashSet<String>();
            ownedNs.add(primaryNs);
            for (String ns : allNs) {
                if (!ns.equals(primaryNs) && (ns.startsWith(primaryNs + "_") || ns.startsWith(safeId + "_"))) {
                    ownedNs.add(ns);
                }
            }
            Map<String, String> nsMap = new HashMap<String, String>();
            for (String ns : ownedNs) {
                if (ns.equals(primaryNs) && !primaryNs.equals(safeId)) nsMap.put(ns, safeId);
            }

            Map<String, byte[]> out = new LinkedHashMap<String, byte[]>();
            Set<String> blocks = new TreeSet<String>();
            Map<String, String> blockstateByPath = new HashMap<String, String>();
            Set<String> oldItemModels = new TreeSet<String>();
            Set<String> newItemModels = new TreeSet<String>();
            Map<String, String> blockModelParents = new HashMap<String, String>();
            List<PendingRecipe> recipes = new ArrayList<PendingRecipe>();
            List<PendingLoot> lootTables = new ArrayList<PendingLoot>();
            List<PendingTag> tags = new ArrayList<PendingTag>();
            int textures = 0;
            int models = 0;

            // First pass: copy assets, collect declarations and pending data files.
            for (String n : names) {
                String ns = null;
                boolean isAsset = false;
                if (n.startsWith("assets/")) {
                    String[] p = n.split("/", 3);
                    if (p.length == 3 && ownedNs.contains(p[1])) { ns = p[1]; isAsset = true; }
                } else if (n.startsWith("data/")) {
                    String[] p = n.split("/", 3);
                    if (p.length == 3 && ownedNs.contains(p[1])) { ns = p[1]; isAsset = false; }
                }
                if (ns == null) continue;
                String outNs = nsMap.containsKey(ns) ? nsMap.get(ns) : ns;
                String[] parts = n.split("/", 3);
                String rel = parts[2];

                if (isAsset) {
                    String outPath = "assets/" + outNs + "/" + rel;
                    boolean copy = false;
                    boolean jsonRewrite = false;
                    boolean model = false;
                    if (rel.startsWith("blockstates/") && rel.endsWith(".json") && rel.length() > "blockstates/".length() + 5) {
                        String bname = rel.substring("blockstates/".length(), rel.length() - 5);
                        blocks.add(bname);
                        blockstateByPath.put(bname, outPath);
                        copy = true; jsonRewrite = true; model = true;
                    } else if (rel.startsWith("models/item/") && rel.endsWith(".json") && rel.length() > "models/item/".length() + 5) {
                        String iname = rel.substring("models/item/".length(), rel.length() - 5);
                        oldItemModels.add(iname);
                        copy = true; jsonRewrite = true; model = true;
                    } else if (rel.startsWith("items/") && rel.endsWith(".json") && rel.length() > "items/".length() + 5) {
                        String iname = rel.substring("items/".length(), rel.length() - 5);
                        newItemModels.add(iname);
                        copy = true; jsonRewrite = true; model = true;
                    } else if (rel.startsWith("models/") && rel.endsWith(".json")) {
                        copy = true; jsonRewrite = true; model = true;
                    } else if (rel.startsWith("textures/") || rel.startsWith("sounds/") || rel.equals("sounds.json")) {
                        copy = true;
                        if (rel.startsWith("textures/")) textures++;
                    } else if (rel.startsWith("lang/") && rel.endsWith(".json")) {
                        copy = true; jsonRewrite = false;
                    } else if (rel.startsWith("particles/") || rel.startsWith("atlases/") || rel.startsWith("equipment/")) {
                        copy = true; jsonRewrite = rel.endsWith(".json");
                    }
                    if (copy) {
                        byte[] data = readEntry(zip, n);
                        if (jsonRewrite || rel.endsWith(".json")) {
                            String txt = new String(data, UTF8);
                            txt = rewriteNs(txt, nsMap);
                            if (txt.contains("\"parent\"")) blockModelParents.put(outPath, txt);
                            data = txt.getBytes(UTF8);
                        }
                        out.put(outPath, data);
                        if (model) models++;
                    }
                } else {
                    // Map old plural data folders to the 1.21+/26.x singular names.
                    if (rel.startsWith("recipes/")) rel = "recipe/" + rel.substring("recipes/".length());
                    else if (rel.startsWith("loot_tables/")) rel = "loot_table/" + rel.substring("loot_tables/".length());
                    else if (rel.startsWith("tags/blocks/")) rel = "tags/block/" + rel.substring("tags/blocks/".length());
                    else if (rel.startsWith("tags/items/")) rel = "tags/item/" + rel.substring("tags/items/".length());
                    else if (rel.startsWith("tags/fluids/")) rel = "tags/fluid/" + rel.substring("tags/fluids/".length());
                    else if (rel.startsWith("tags/entity_types/")) rel = "tags/entity_type/" + rel.substring("tags/entity_types/".length());
                    else if (rel.startsWith("tags/functions/")) continue;
                    else if (rel.startsWith("tags/worldgen/")) { /* keep biome/structure tags below */ }
                    else if (rel.startsWith("tags/")) { /* other tag kinds may still be safe */ }
                    String outPath = "data/" + outNs + "/" + rel;
                    if (rel.startsWith("recipe/") && rel.endsWith(".json")) {
                        PendingRecipe pr = new PendingRecipe();
                        pr.path = outPath;
                        pr.text = new String(readEntry(zip, n), UTF8);
                        recipes.add(pr);
                    } else if (rel.startsWith("loot_table/") && rel.endsWith(".json")) {
                        PendingLoot pl = new PendingLoot();
                        pl.path = outPath;
                        pl.text = new String(readEntry(zip, n), UTF8);
                        lootTables.add(pl);
                    } else if (rel.startsWith("tags/") && rel.endsWith(".json")) {
                        // Only copy block/item/fluid/entity tags; other tag directories
                        // may use schemas this build does not know.
                        if (rel.startsWith("tags/block/") || rel.startsWith("tags/item/")
                                || rel.startsWith("tags/fluid/") || rel.startsWith("tags/entity_type/")
                                || rel.startsWith("tags/game_event/") || rel.startsWith("tags/worldgen/")) {
                            PendingTag pt = new PendingTag();
                            pt.path = outPath;
                            pt.text = new String(readEntry(zip, n), UTF8);
                            tags.add(pt);
                        }
                    }
                }
            }

            // Infer standalone items (any item model not representing a declared block).
            Set<String> standaloneItems = new TreeSet<String>();
            for (String s : oldItemModels) if (!blocks.contains(s)) standaloneItems.add(s);
            for (String s : newItemModels) if (!blocks.contains(s)) standaloneItems.add(s);

            Set<String> declaredIds = new HashSet<String>();
            for (String b : blocks) declaredIds.add(safeId + ":" + b);
            for (String i : standaloneItems) declaredIds.add(safeId + ":" + i);

            // Emit block declarations, block item models and default block loot.
            for (String b : blocks) {
                String bsPath = blockstateByPath.get(b);
                String bsText = bsPath != null && out.containsKey(bsPath) ? new String(out.get(bsPath), UTF8) : "";
                String template = chooseBlockTemplate(b, bsText, blockModelParents);
                JSONObject decl = new JSONObject();
                decl.put("template", template);
                putJson(out, "data/" + safeId + "/horizon/block/" + b + ".json", decl.toString(2));
                r.blocks++;

                // Item model definition (26.3 uses assets/<ns>/items/<name>.json).
                String itemDefPath = "assets/" + safeId + "/items/" + b + ".json";
                if (!out.containsKey(itemDefPath)) {
                    String modelId;
                    if (oldItemModels.contains(b)) modelId = safeId + ":item/" + b;
                    else modelId = safeId + ":block/" + b;
                    putJson(out, itemDefPath, itemModelDef(modelId).toString());
                }
            }
            // Emit standalone item declarations + item definition wrappers for old model jars.
            for (String i : standaloneItems) {
                JSONObject decl = new JSONObject();
                decl.put("template", chooseItemTemplate(i));
                putJson(out, "data/" + safeId + "/horizon/item/" + i + ".json", decl.toString(2));
                r.items++;
                if (oldItemModels.contains(i) && !newItemModels.contains(i)) {
                    putJson(out, "assets/" + safeId + "/items/" + i + ".json",
                            itemModelDef(safeId + ":item/" + i).toString());
                }
            }
            // Block items also count toward the item total for the report.
            r.items += r.blocks;

            // Ensure en_us names for declared blocks/items.
            JSONObject enUs = new JSONObject();
            byte[] oldLang = out.get("assets/" + safeId + "/lang/en_us.json");
            if (oldLang != null) {
                try { enUs = new JSONObject(new String(oldLang, UTF8)); } catch (Exception ignored) {}
            }
            for (String b : blocks) {
                String key = "block." + safeId + "." + b;
                if (!enUs.has(key)) enUs.put(key, prettyName(b));
            }
            for (String i : standaloneItems) {
                String key = "item." + safeId + "." + i;
                if (!enUs.has(key)) enUs.put(key, prettyName(i));
            }
            if (enUs.length() > 0) {
                putJson(out, "assets/" + safeId + "/lang/en_us.json", enUs.toString(2));
            }

            // Synthetic default loot tables for blocks that didn't ship one.
            Set<String> existingLootPaths = new HashSet<String>();
            for (PendingLoot pl : lootTables) existingLootPaths.add(pl.path);
            for (String pl : existingLootPaths) {
                if (!pl.equals("data/" + safeId + "/loot_table/blocks/" + pl.substring(pl.lastIndexOf('/') + 1))) {
                    // path equality only checked below; loop kept simple
                }
            }
            // Track block loot tables that survive validation.
            Set<String> keptBlockLootNames = new HashSet<String>();
            for (PendingLoot pl : lootTables) {
                String txt;
                try {
                    JSONObject obj = new JSONObject(rewriteNs(pl.text, nsMap));
                    if (hasUndeclaredOwnId(obj, safeId, declaredIds)) {
                        r.skippedLoot++;
                        r.warnings.add("跳过战利品表 " + baseName(pl.path) + "（引用了未迁移的模组物品）");
                        continue;
                    }
                    txt = obj.toString(2);
                } catch (Exception e) {
                    r.skippedLoot++;
                    r.warnings.add("跳过无法解析的战利品表 " + baseName(pl.path));
                    continue;
                }
                out.put(pl.path, txt.getBytes(UTF8));
                r.lootTables++;
                if (pl.path.startsWith("data/" + safeId + "/loot_table/blocks/") && pl.path.endsWith(".json")) {
                    keptBlockLootNames.add(pl.path.substring(("data/" + safeId + "/loot_table/blocks/").length(),
                            pl.path.length() - 5));
                }
            }
            for (String b : blocks) {
                if (!keptBlockLootNames.contains(b)) {
                    JSONObject loot = defaultBlockLoot(safeId, b);
                    putJson(out, "data/" + safeId + "/loot_table/blocks/" + b + ".json", loot.toString(2));
                    r.lootTables++;
                }
            }

            // Normalize and filter recipes.
            Set<String> tagPathsInJar = new HashSet<String>();
            for (PendingTag pt : tags) tagPathsInJar.add(pt.path);
            for (PendingRecipe pr : recipes) {
                try {
                    JSONObject src = new JSONObject(rewriteNs(pr.text, nsMap));
                    JSONObject norm = normalizeRecipe(src);
                    if (norm == null) {
                        r.skippedRecipes++;
                        r.warnings.add("跳过不支持的配方类型 " + baseName(pr.path));
                        continue;
                    }
                    if (hasUndeclaredOwnId(norm, safeId, declaredIds)) {
                        r.skippedRecipes++;
                        r.warnings.add("跳过配方 " + baseName(pr.path) + "（引用了未迁移的模组物品）");
                        continue;
                    }
                    out.put(pr.path, norm.toString(2).getBytes(UTF8));
                    r.recipes++;
                } catch (Exception e) {
                    r.skippedRecipes++;
                    r.warnings.add("跳过无法解析的配方 " + baseName(pr.path));
                }
            }

            // Filter tags so they never point at undeclared own ids or missing own tags.
            for (PendingTag pt : tags) {
                try {
                    JSONObject src = new JSONObject(rewriteNs(pt.text, nsMap));
                    JSONArray vals = src.optJSONArray("values");
                    if (vals == null) continue;
                    JSONArray kept = new JSONArray();
                    for (int i = 0; i < vals.length(); i++) {
                        Object v = vals.opt(i);
                        String id = null;
                        if (v instanceof String) id = (String) v;
                        else if (v instanceof JSONObject) {
                            id = ((JSONObject) v).optString("id", "");
                            if (id.isEmpty()) continue;
                        }
                        if (id == null || id.isEmpty()) continue;
                        if (id.startsWith("#")) {
                            String ref = id.substring(1);
                            if (ref.startsWith(safeId + ":")) {
                                String rel = ref.substring(safeId.length() + 1);
                                String folder = pt.path.substring(("data/" + safeId + "/tags/").length());
                                int slash = folder.indexOf('/');
                                String kind = slash >= 0 ? folder.substring(0, slash) : folder;
                                String refPath = "data/" + safeId + "/tags/" + kind + "/" + rel + ".json";
                                if (!tagPathsInJar.contains(refPath)) continue;
                            }
                            kept.put(id);
                        } else if (id.startsWith(safeId + ":")) {
                            if (declaredIds.contains(id)) kept.put(id);
                        } else {
                            kept.put(id);
                        }
                    }
                    if (kept.length() == 0) continue;
                    src.put("values", kept);
                    out.put(pt.path, src.toString(2).getBytes(UTF8));
                    r.tags++;
                } catch (Exception e) {
                    r.warnings.add("跳过无法解析的标签 " + baseName(pt.path));
                }
            }

            // Optional icon (only when it satisfies Horizon's square PNG / <=512px / <=256KiB rule).
            byte[] icon = pickIcon(zip, meta, primaryNs);
            if (icon != null) {
                out.put("icon.png", icon);
            } else if (!meta.icon.isEmpty()) {
                r.warnings.add("图标不符合包规则，已跳过（不超过 512x512 且 256KB 的方形 PNG 才会打包）");
            }

            // Manifest.
            StringBuilder toml = new StringBuilder();
            toml.append("id = \"").append(tomlEsc(safeId)).append("\"\n");
            toml.append("name = \"").append(tomlEsc(r.name)).append("\"\n");
            toml.append("version = \"").append(tomlEsc(r.version)).append("\"\n");
            if (!meta.description.isEmpty()) {
                toml.append("description = \"").append(tomlEsc(meta.description)).append("\"\n");
            }
            if (!meta.authors.isEmpty()) {
                toml.append("authors = [");
                for (int i = 0; i < meta.authors.size(); i++) {
                    if (i > 0) toml.append(", ");
                    toml.append("\"").append(tomlEsc(meta.authors.get(i))).append("\"");
                }
                toml.append("]\n");
            }
            if (!meta.license.isEmpty()) {
                toml.append("license = \"").append(tomlEsc(meta.license)).append("\"\n");
            }
            toml.append("api = \"0.2\"\n");
            toml.append("side = \"both\"\n");
            toml.append("capabilities = [\"registries\"]\n");
            List<String> extraNs = new ArrayList<String>();
            for (String ns : ownedNs) {
                if (!ns.equals(primaryNs)) extraNs.add(ns);
            }
            for (String ns : extraNs) {
                if (ns.equals("minecraft")) continue;
                if (extraNs.size() >= 1) break;
            }
            List<String> declaredExtra = new ArrayList<String>();
            for (String ns : extraNs) {
                String mapped = nsMap.containsKey(ns) ? nsMap.get(ns) : ns;
                if (!mapped.equals(safeId) && !declaredExtra.contains(mapped)) declaredExtra.add(mapped);
            }
            if (!declaredExtra.isEmpty()) {
                toml.append("namespaces = [");
                for (int i = 0; i < declaredExtra.size(); i++) {
                    if (i > 0) toml.append(", ");
                    toml.append("\"").append(tomlEsc(declaredExtra.get(i))).append("\"");
                }
                toml.append("]\n");
            }
            toml.append("\n# Converted from Java mod ").append(r.name).append(" ").append(r.version)
                    .append(" by NCLR-Android JavaModConverter\n");

            File outFile = new File(modsDir, safeId + ".hmod");
            File tmp = new File(modsDir, ".convert-" + safeId + "-" + System.currentTimeMillis() + ".hmod");
            writeHmod(tmp, toml.toString(), out);
            if (outFile.exists()) outFile.delete();
            if (!tmp.renameTo(outFile)) {
                copyFile(tmp, outFile);
                tmp.delete();
            }
            r.outFile = outFile;
            r.textures = textures;
            r.models = models;
            int classCount = 0;
            for (String n : names) if (n.endsWith(".class")) classCount++;
            r.classes = classCount;
            r.mixins = meta.mixins;
            r.loader = meta.loader;
            r.license = meta.license;
            try {
                File migrations = new File(modsDir.getParentFile(), "migrations");
                if (!migrations.exists()) migrations.mkdirs();
                File rustZip = new File(migrations, safeId + "-rust.zip");
                writeRustProject(rustZip, safeId, r, meta, toml.toString(), out);
                r.rustProjectFile = rustZip;
            } catch (Exception e) {
                r.warnings.add("Rust 工程生成失败：" + e.getMessage());
            }

            r.textures = textures;
            r.models = models;
            if (r.warnings.size() > MAX_WARNINGS) r.warnings.add("……另有 " + (r.warnings.size() - MAX_WARNINGS) + " 条提示");
            return r;
        } finally {
            zip.close();
        }
    }

    // ------------------------------------------------------------------
    // Metadata
    // ------------------------------------------------------------------

    private static Meta readMeta(ZipFile zip) {
        Meta m = new Meta();
        String txt = readText(zip, "fabric.mod.json");
        if (txt != null) {
            try {
                JSONObject o = new JSONObject(txt);
                m.id = o.optString("id", "");
                m.name = o.optString("name", "");
                m.version = o.optString("version", "");
                m.description = o.optString("description", "");
                Object lic = o.opt("license");
                if (lic instanceof String) m.license = (String) lic;
                else if (lic instanceof JSONArray && ((JSONArray) lic).length() > 0) {
                    m.license = String.valueOf(((JSONArray) lic).opt(0));
                }
                JSONArray au = o.optJSONArray("authors");
                if (au != null) {
                    for (int i = 0; i < au.length(); i++) {
                        Object a = au.opt(i);
                        if (a instanceof String) m.authors.add((String) a);
                        else if (a instanceof JSONObject) {
                            String n = ((JSONObject) a).optString("name", "");
                            if (!n.isEmpty()) m.authors.add(n);
                        }
                    }
                }
                Object ic = o.opt("icon");
                if (ic instanceof String) m.icon = (String) ic;
                else if (ic instanceof JSONObject) {
                    JSONObject io = (JSONObject) ic;
                    String pick = io.optString("128", io.optString("64", io.optString("32", "")));
                    if (!pick.isEmpty()) m.icon = pick;
                }
                String contact = o.optString("homepage", "");
                if (contact.isEmpty()) {
                    Object c = o.opt("contact");
                    if (c instanceof JSONObject) contact = ((JSONObject) c).optString("homepage", "");
                }
                m.source = contact;
                m.loader = "Fabric/Quilt";
                Object dep = o.opt("depends");
                if (dep instanceof JSONObject) {
                    java.util.Iterator<String> it = ((JSONObject) dep).keys();
                    while (it.hasNext()) m.deps.add(it.next());
                }
                Object mx = o.opt("mixins");
                if (mx instanceof JSONArray) m.mixins = ((JSONArray) mx).length();
                else if (mx instanceof JSONObject) m.mixins = 1;
                return m;
            } catch (Exception ignored) {}
        }
        for (String path : new String[]{"META-INF/neoforge.mods.toml", "META-INF/mods.toml"}) {
            String toml = readText(zip, path);
            if (toml != null) {
                try {
                    // Take the first [[mods]] block.
                    int idx = toml.indexOf("[[mods]]");
                    String block = idx >= 0 ? toml.substring(idx) : toml;
                    String[] lines = block.split("\r?\n");
                    for (String line : lines) {
                        String s = line.trim();
                        if (s.isEmpty() || s.startsWith("#")) continue;
                        if (s.startsWith("[") && !s.startsWith("[[mods]]") && block != toml) break;
                        int eq = s.indexOf('=');
                        if (eq < 0) continue;
                        String k = s.substring(0, eq).trim();
                        String v = s.substring(eq + 1).trim();
                        v = v.replaceAll("\\s+#.*$", "").trim();
                        v = unquote(v);
                        if ("modId".equals(k) && m.id.isEmpty()) m.id = v;
                        else if ("displayName".equals(k) && m.name.isEmpty()) m.name = v;
                        else if ("version".equals(k) && (m.version.isEmpty() || "${file.jarVersion}".equals(v))) m.version = v;
                        else if ("description".equals(k) && m.description.isEmpty()) m.description = v;
                        else if ("license".equals(k) && m.license.isEmpty()) m.license = v;
                        else if ("displayURL".equals(k) && m.source.isEmpty()) m.source = v;
                        else if ("authors".equals(k) && m.authors.isEmpty()) m.authors.add(v);
                        else if ("logoFile".equals(k) && m.icon.isEmpty()) m.icon = v;
                    }
                    if (m.id.isEmpty()) {
                        Matcher mm = Pattern.compile("modId\\s*=\\s*\"([a-z0-9_.-]+)\"").matcher(toml);
                        if (mm.find()) m.id = mm.group(1);
                    }
                    if (!m.id.isEmpty() || !m.name.isEmpty()) {
                        m.source = "Forge/NeoForge";
                        m.loader = path.contains("neoforge") ? "NeoForge" : "Forge";
                        Matcher dm = Pattern.compile("modId\\s*=\\s*\"([^\"]+)\"").matcher(toml);
                        while (dm.find()) { if (!dm.group(1).equals(m.id) && !m.deps.contains(dm.group(1))) m.deps.add(dm.group(1)); }
                        Matcher mxm = Pattern.compile("mixins\\s*=\\s*\\[([^\\]]*)\\]").matcher(toml);
                        if (mxm.find() && !mxm.group(1).trim().isEmpty()) m.mixins = mxm.group(1).split(",").length;
                        return m;
                    }
                } catch (Exception ignored) {}
            }
        }
        return m;
    }

    private static String unquote(String v) {
        if (v.length() >= 2 && ((v.startsWith("\"") && v.endsWith("\""))
                || (v.startsWith("'") && v.endsWith("'")))) {
            return v.substring(1, v.length() - 1);
        }
        return v;
    }

    private static byte[] pickIcon(ZipFile zip, Meta meta, String primaryNs) {
        if (meta.icon == null || meta.icon.isEmpty()) return null;
        String[] candidates = new String[]{
                meta.icon,
                "assets/" + primaryNs + "/" + meta.icon,
                meta.icon.startsWith("/") ? meta.icon.substring(1) : "/" + meta.icon
        };
        for (String c : candidates) {
            ZipEntry e = zip.getEntry(c);
            if (e == null) continue;
            try {
                byte[] data = readEntry(zip, c);
                if (data.length == 0 || data.length > 256 * 1024) continue;
                BitmapFactory.Options opt = new BitmapFactory.Options();
                opt.inJustDecodeBounds = true;
                BitmapFactory.decodeByteArray(data, 0, data.length, opt);
                if (opt.outWidth <= 0 || opt.outHeight <= 0) continue;
                if (opt.outWidth != opt.outHeight || opt.outWidth > 512) continue;
                return data;
            } catch (Exception ignored) {}
        }
        return null;
    }

    // ------------------------------------------------------------------
    // Templates
    // ------------------------------------------------------------------

    private static String chooseBlockTemplate(String name, String blockstate, Map<String, String> modelParents) {
        String n = name.toLowerCase(Locale.ROOT);
        if (n.endsWith("_wall_sign")) return "minecraft:oak_wall_sign";
        if (n.endsWith("_sign")) return "minecraft:oak_sign";
        if (n.endsWith("_wall_hanging_sign")) return "minecraft:oak_wall_hanging_sign";
        if (n.endsWith("_hanging_sign")) return "minecraft:oak_hanging_sign";
        if (n.endsWith("_wall_torch")) return "minecraft:wall_torch";
        if (n.endsWith("_torch")) return "minecraft:torch";
        if (n.endsWith("_fence_gate")) return "minecraft:oak_fence_gate";
        if (n.endsWith("_fence")) return "minecraft:oak_fence";
        if (n.endsWith("_trapdoor")) return "minecraft:oak_trapdoor";
        if (n.endsWith("_door")) return "minecraft:oak_door";
        if (n.endsWith("_pressure_plate")) return "minecraft:oak_pressure_plate";
        if (n.endsWith("_button")) return "minecraft:oak_button";
        if (n.endsWith("_wall")) return "minecraft:cobblestone_wall";
        if (n.endsWith("_stairs")) return "minecraft:oak_stairs";
        if (n.endsWith("_slab")) return "minecraft:oak_slab";
        if (n.endsWith("_pane")) return "minecraft:glass_pane";
        if (n.endsWith("_carpet")) return "minecraft:white_carpet";
        if (n.endsWith("_leaves")) return "minecraft:oak_leaves";
        if (n.endsWith("_sapling")) return "minecraft:oak_sapling";
        if (n.endsWith("_planks")) return "minecraft:oak_planks";
        if (n.endsWith("_log") || n.endsWith("_wood") || n.endsWith("_stem") || n.endsWith("_hyphae")) {
            return "minecraft:oak_log";
        }
        if (n.contains("glass")) return "minecraft:glass";
        if (n.contains("lantern")) return "minecraft:lantern";
        if (n.contains("campfire")) return "minecraft:campfire";
        if (n.contains("bars")) return "minecraft:iron_bars";
        // Horizon has no standalone chain block; iron bars is the closest valid template.
        if (n.contains("chain")) return "minecraft:iron_bars";
        if (n.contains("brick")) return "minecraft:bricks";

        // Fall back to the blockstate's model parent.
        if (blockstate != null && !blockstate.isEmpty()) {
            try {
                JSONObject bs = new JSONObject(blockstate);
                String model = firstModelRef(bs);
                if (model != null) {
                    String path = model.contains(":") ? model.substring(model.indexOf(':') + 1) : model;
                    String key = model.contains(":") ? "assets/" + model.substring(0, model.indexOf(':'))
                            + "/models/" + path + ".json" : null;
                    String parentText = key != null ? modelParents.get(key) : null;
                    if (parentText == null) {
                        // find by suffix matching any model path
                        for (Map.Entry<String, String> mp : modelParents.entrySet()) {
                            if (mp.getKey().endsWith("/models/" + path + ".json")) {
                                parentText = mp.getValue();
                                break;
                            }
                        }
                    }
                    if (parentText != null) {
                        if (parentText.contains("block/cross") || parentText.contains("block/flower")) {
                            return "minecraft:poppy";
                        }
                        if (parentText.contains("block/crop")) return "minecraft:wheat";
                        if (parentText.contains("block/leaves")) return "minecraft:oak_leaves";
                        if (parentText.contains("block/sapling")) return "minecraft:oak_sapling";
                    }
                }
                String s = bs.toString();
                if (s.contains("\"axis\"") && s.contains("\"facing\"")) {
                    // axis-only logs, otherwise fall through to solid stone
                    if (!s.contains("\"facing\"")) return "minecraft:oak_log";
                }
            } catch (Exception ignored) {}
        }
        return "minecraft:stone";
    }

    private static String firstModelRef(JSONObject bs) {
        JSONObject variants = bs.optJSONObject("variants");
        if (variants != null) {
            java.util.Iterator<String> it = variants.keys();
            while (it.hasNext()) {
                Object v = variants.opt(it.next());
                if (v instanceof JSONObject) {
                    String m = ((JSONObject) v).optString("model", "");
                    if (!m.isEmpty()) return m;
                } else if (v instanceof JSONArray && ((JSONArray) v).length() > 0) {
                    Object f = ((JSONArray) v).opt(0);
                    if (f instanceof JSONObject) {
                        String m = ((JSONObject) f).optString("model", "");
                        if (!m.isEmpty()) return m;
                    }
                }
            }
        }
        JSONArray multi = bs.optJSONArray("multipart");
        if (multi != null) {
            for (int i = 0; i < multi.length(); i++) {
                Object part = multi.opt(i);
                if (part instanceof JSONObject) {
                    Object ap = ((JSONObject) part).opt("apply");
                    if (ap instanceof JSONObject) {
                        String m = ((JSONObject) ap).optString("model", "");
                        if (!m.isEmpty()) return m;
                    }
                }
            }
        }
        return null;
    }

    private static String chooseItemTemplate(String name) {
        String n = name.toLowerCase(Locale.ROOT);
        if (n.endsWith("_sword")) return "minecraft:iron_sword";
        if (n.endsWith("_pickaxe")) return "minecraft:iron_pickaxe";
        if (n.endsWith("_axe")) return "minecraft:iron_axe";
        if (n.endsWith("_shovel")) return "minecraft:iron_shovel";
        if (n.endsWith("_hoe")) return "minecraft:iron_hoe";
        if (n.endsWith("_helmet") || n.endsWith("_hat") || n.endsWith("_cap")) return "minecraft:iron_helmet";
        if (n.endsWith("_chestplate") || n.endsWith("_tunic")) return "minecraft:iron_chestplate";
        if (n.endsWith("_leggings") || n.endsWith("_pants")) return "minecraft:iron_leggings";
        if (n.endsWith("_boots")) return "minecraft:iron_boots";
        if (n.endsWith("_bow")) return "minecraft:bow";
        if (n.endsWith("_fishing_rod")) return "minecraft:fishing_rod";
        if (n.endsWith("_apple")) return "minecraft:apple";
        if (n.endsWith("_bread")) return "minecraft:bread";
        if (n.contains("bucket")) return "minecraft:bucket";
        return "minecraft:paper";
    }

    private static JSONObject itemModelDef(String modelId) {
        try {
            JSONObject model = new JSONObject();
            model.put("type", "minecraft:model");
            model.put("model", modelId);
            JSONObject def = new JSONObject();
            def.put("model", model);
            return def;
        } catch (Exception e) {
            return new JSONObject();
        }
    }

    private static JSONObject defaultBlockLoot(String ns, String blockName) {
        try {
            JSONObject cond = new JSONObject();
            cond.put("type", "minecraft:survives_explosion");
            JSONObject entry = new JSONObject();
            entry.put("type", "minecraft:item");
            entry.put("name", ns + ":" + blockName);
            JSONArray entries = new JSONArray();
            entries.put(entry);
            JSONObject pool = new JSONObject();
            pool.put("condition", cond);
            pool.put("entries", entries);
            pool.put("rolls", 1);
            JSONArray pools = new JSONArray();
            pools.put(pool);
            JSONObject loot = new JSONObject();
            loot.put("type", "minecraft:block");
            loot.put("pools", pools);
            loot.put("random_sequence", ns + ":blocks/" + blockName);
            return loot;
        } catch (Exception e) {
            return new JSONObject();
        }
    }

    // ------------------------------------------------------------------
    // Recipes
    // ------------------------------------------------------------------

    private static JSONObject normalizeRecipe(JSONObject src) {
        try {
            String type = src.optString("type", "");
            if (type.isEmpty()) return null;
            if (type.startsWith("minecraft:crafting_special_") || type.equals("minecraft:crafting_complex")) return null;
            if (!(type.equals("minecraft:crafting_shaped") || type.equals("minecraft:crafting_shapeless")
                    || type.equals("minecraft:smelting") || type.equals("minecraft:blasting")
                    || type.equals("minecraft:smoking") || type.equals("minecraft:campfire_cooking")
                    || type.equals("minecraft:stonecutting") || type.equals("minecraft:smithing_transform")
                    || type.equals("minecraft:smithing_trim"))) {
                return null;
            }
            JSONObject out = new JSONObject();
            out.put("type", type);
            if (src.has("group") && src.optString("group", "").length() > 0) {
                out.put("group", src.optString("group"));
            }
            String cat = src.optString("category", "");
            if (type.equals("minecraft:crafting_shaped") || type.equals("minecraft:crafting_shapeless")) {
                if (cat.equals("building") || cat.equals("redstone") || cat.equals("equipment") || cat.equals("misc")) {
                    out.put("category", cat);
                }
            } else if (cat.equals("food") || cat.equals("blocks") || cat.equals("misc")) {
                out.put("category", cat);
            }

            if (type.equals("minecraft:crafting_shaped")) {
                JSONArray pattern = src.optJSONArray("pattern");
                if (pattern == null) return null;
                out.put("pattern", pattern);
                JSONObject key = src.optJSONObject("key");
                if (key == null) return null;
                JSONObject nkey = new JSONObject();
                java.util.Iterator<String> it = key.keys();
                while (it.hasNext()) {
                    String k = it.next();
                    Object ing = normalizeIngredient(key.opt(k));
                    if (ing == null) return null;
                    nkey.put(k, ing);
                }
                out.put("key", nkey);
                Object res = normalizeResult(src.opt("result"));
                if (res == null) return null;
                out.put("result", res);
            } else if (type.equals("minecraft:crafting_shapeless")) {
                JSONArray ings = src.optJSONArray("ingredients");
                if (ings == null) return null;
                JSONArray nings = new JSONArray();
                for (int i = 0; i < ings.length(); i++) {
                    Object ing = normalizeIngredient(ings.opt(i));
                    if (ing == null) return null;
                    nings.put(ing);
                }
                out.put("ingredients", nings);
                Object res = normalizeResult(src.opt("result"));
                if (res == null) return null;
                out.put("result", res);
            } else if (type.equals("minecraft:smelting") || type.equals("minecraft:blasting")
                    || type.equals("minecraft:smoking") || type.equals("minecraft:campfire_cooking")) {
                Object ing = normalizeIngredient(src.opt("ingredient"));
                Object res = normalizeResult(src.opt("result"));
                if (ing == null || res == null) return null;
                out.put("ingredient", ing);
                out.put("result", res);
                if (src.has("experience")) out.put("experience", src.optDouble("experience", 0.0));
                if (src.has("cookingtime")) out.put("cookingtime", src.optInt("cookingtime", 200));
            } else if (type.equals("minecraft:stonecutting")) {
                Object ing = normalizeIngredient(src.opt("ingredient"));
                Object res = normalizeResult(src.opt("result"));
                if (ing == null || res == null) return null;
                out.put("ingredient", ing);
                out.put("result", res);
            } else if (type.equals("minecraft:smithing_transform")) {
                Object t = normalizeIngredient(src.opt("template"));
                Object b = normalizeIngredient(src.opt("base"));
                Object a = normalizeIngredient(src.opt("addition"));
                Object res = normalizeResult(src.opt("result"));
                if (t == null || b == null || a == null || res == null) return null;
                out.put("template", t);
                out.put("base", b);
                out.put("addition", a);
                out.put("result", res);
            } else if (type.equals("minecraft:smithing_trim")) {
                Object t = normalizeIngredient(src.opt("template"));
                Object b = normalizeIngredient(src.opt("base"));
                Object a = normalizeIngredient(src.opt("addition"));
                if (t == null || b == null || a == null) return null;
                out.put("template", t);
                out.put("base", b);
                out.put("addition", a);
            }
            return out;
        } catch (Exception e) {
            return null;
        }
    }

    private static Object normalizeIngredient(Object ing) {
        try {
            if (ing == null) return null;
            if (ing instanceof String) return ing;
            if (ing instanceof JSONObject) {
                JSONObject o = (JSONObject) ing;
                if (o.has("item")) return o.optString("item");
                if (o.has("tag")) return "#" + o.optString("tag");
                if (o.has("id")) return o.optString("id");
                if (o.has("children")) return normalizeIngredient(o.opt("children"));
                return null;
            }
            if (ing instanceof JSONArray) {
                JSONArray arr = (JSONArray) ing;
                JSONArray out = new JSONArray();
                for (int i = 0; i < arr.length(); i++) {
                    Object v = normalizeIngredient(arr.opt(i));
                    if (v != null) out.put(v);
                }
                if (out.length() == 0) return null;
                if (out.length() == 1) return out.opt(0);
                return out;
            }
        } catch (Exception ignored) {}
        return null;
    }

    private static Object normalizeResult(Object res) {
        try {
            if (res == null) return null;
            if (res instanceof String) {
                JSONObject o = new JSONObject();
                o.put("id", res);
                return o;
            }
            if (res instanceof JSONObject) {
                JSONObject s = (JSONObject) res;
                String id = s.optString("id", "");
                if (id.isEmpty()) id = s.optString("item", "");
                if (id.isEmpty()) return null;
                JSONObject o = new JSONObject();
                o.put("id", id);
                int count = s.optInt("count", 1);
                if (count > 1) o.put("count", count);
                return o;
            }
        } catch (Exception ignored) {}
        return null;
    }

    // ------------------------------------------------------------------
    // Validation helpers
    // ------------------------------------------------------------------

    private static boolean hasUndeclaredOwnId(Object v, String ns, Set<String> declared) {
        try {
            if (v instanceof JSONObject) {
                JSONObject o = (JSONObject) v;
                java.util.Iterator<String> it = o.keys();
                while (it.hasNext()) {
                    String k = it.next();
                    if (k.startsWith("!") || k.contains(":") || k.equals("random_sequence") || k.equals("type") || k.equals("condition") || k.equals("model") || k.equals("parent")) continue;
                    if (hasUndeclaredOwnId(o.opt(k), ns, declared)) return true;
                }
            } else if (v instanceof JSONArray) {
                JSONArray a = (JSONArray) v;
                for (int i = 0; i < a.length(); i++) {
                    if (hasUndeclaredOwnId(a.opt(i), ns, declared)) return true;
                }
            } else if (v instanceof String) {
                String s = ((String) v).trim();
                int start = 0;
                if (s.startsWith("#")) start = 1;
                s = s.substring(start);
                if (s.startsWith(ns + ":")) {
                    if (!declared.contains(s)) return true;
                }
            }
        } catch (Exception ignored) {}
        return false;
    }

    private static String rewriteNs(String text, Map<String, String> nsMap) {
        if (nsMap.isEmpty() || text == null) return text;
        String out = text;
        for (Map.Entry<String, String> e : nsMap.entrySet()) {
            if (e.getKey().equals(e.getValue())) continue;
            out = out.replace(e.getKey() + ":", e.getValue() + ":");
        }
        return out;
    }

    // ------------------------------------------------------------------
    // IO / misc
    // ------------------------------------------------------------------

    private static void putJson(Map<String, byte[]> out, String path, String json) {
        out.put(path, json.getBytes(UTF8));
    }

    private static void writeRustProject(File file, String safeId, Result r, Meta meta, String manifest,
                                         Map<String, byte[]> hmodEntries) throws Exception {
        ZipOutputStream zos = new ZipOutputStream(new FileOutputStream(file));
        try {
            String cargoVersion = r.version.matches("[0-9]+\\.[0-9]+\\.[0-9]+([-.+][A-Za-z0-9.-]+)?") ? r.version : "0.1.0";
            String cargo = "[package]\n"
                    + "name = \"mod-" + safeId + "\"\n"
                    + "version = \"" + cargoVersion + "\"\n"
                    + "edition = \"2024\"\n\n"
                    + "[dependencies]\n"
                    + "# The pinned SDK's API crate, fetched into .horizon/sdk/ by any `cargo horizon-mod` command.\n"
                    + "horizon-mod-api = { path = \".horizon/sdk/api/crates/horizon-mod-api\" }\n\n"
                    + "# The SDK build this mod is made for: `cargo horizon-mod update` moves it.\n"
                    + "[package.metadata.horizon]\n"
                    + "sdk = \"nightly\"\n";
            StringBuilder lib = new StringBuilder();
            lib.append("//! Rust port scaffold generated by NCLR-Android JavaModConverter.\n");
            lib.append("//! Auto-extracted content in data/ and assets/ is already playable as a content mod.\n");
            lib.append("//! Java code (classes: ").append(r.classes).append(", mixin configs: ").append(r.mixins)
                    .append(") is NOT decompiled or translated; add the behaviour you need as hooks below.\n");
            lib.append("//! Look hooks up with `cargo horizon-mod hooks <words>`.\n\n");
            lib.append("use mod_api::{self, Hooks};\n\n");
            lib.append("#[derive(Default)]\nstruct Mod;\n\n");
            lib.append("#[mod_api::horizon_mod]\nimpl Hooks for Mod {\n");
            lib.append("    // TODO: implement ported behaviour hooks here.\n");
            lib.append("}\n");
            StringBuilder port = new StringBuilder();
            port.append("# Port: ").append(r.name).append("\n\n");
            port.append("- Original: ").append(r.name).append(" ").append(r.version).append(" (").append(meta.loader)
                    .append(")").append(meta.source.isEmpty() ? "" : " - " + meta.source).append("\n");
            port.append("- Licence: ").append(meta.license.isEmpty() ? "not declared in metadata" : meta.license)
                    .append(" -> confirm permission before publishing\n");
            port.append("- Authors: ").append(meta.authors.isEmpty() ? "unknown" : joinList(meta.authors)).append("\n");
            port.append("- Horizon pin: nightly (run `cargo horizon-mod update` to move it)\n");
            port.append("- Shape: wasm / content\n");
            port.append("- Scope: auto-migrated content data; Java behaviour ported manually.\n\n");
            port.append("## Auto-extracted content\n\n");
            port.append("| Kind | Count |\n|---|---|\n");
            port.append("| Blocks | ").append(r.blocks).append(" |\n");
            port.append("| Items | ").append(r.items).append(" |\n");
            port.append("| Recipes | ").append(r.recipes).append(" |\n");
            port.append("| Loot tables | ").append(r.lootTables).append(" |\n");
            port.append("| Tags | ").append(r.tags).append(" |\n");
            port.append("| Textures | ").append(r.textures).append(" |\n");
            port.append("| Models | ").append(r.models).append(" |\n");
            port.append("| Java classes (not translated) | ").append(r.classes).append(" |\n");
            port.append("| Mixin configs (not translated) | ").append(r.mixins).append(" |\n\n");
            port.append("## Behaviour\n\n");
            port.append("Evidence: `observed:` `data:` `docs:` `author:` `vanilla:` `assumed:`.\n");
            port.append("Status: `todo`, `coded`, `done`, `adapted`, `blocked`, `dropped`.\n\n");
            port.append("| ID | Behaviour | Evidence | Horizon home | Proof | Status |\n|---|---|---|---|---|---|\n");
            port.append("| B1 | Java-side gameplay / GUI / AI / networking | assumed:requires manual port | Hooks / Parts | | todo |\n\n");
            port.append("## Libraries / Dependencies\n\n");
            port.append(meta.deps.isEmpty() ? "No dependencies declared.\n" : joinList(meta.deps) + "\n\n");
            port.append("## Notes\n\n");
            port.append("- Blocks/items/recipes/tags/models/textures were mechanically remapped from Java data formats. Template matching for non-cube blocks is heuristic.\n");
            port.append("- Java behaviour cannot be mechanically translated to Rust; use the official `port-mod-to-horizon` workflow and the pinned SDK.\n");
            if (!r.warnings.isEmpty()) {
                port.append("- Conversion warnings:\n");
                for (String w : r.warnings) port.append("  - ").append(w).append("\n");
            }
            StringBuilder readme = new StringBuilder();
            readme.append("# ").append(r.name).append(" — Horizon Rust 工程\n\n");
            readme.append("由 NCLR Android 的 JavaModConverter 一键生成；同时已生成可直接加载的 `").append(safeId).append(".hmod`。\n\n");
            readme.append("## 构建\n\n```sh\ncargo horizon-mod build --wasm\n```\n\n");
            readme.append("- `data/`、`assets/`、`icon.png`：已自动转换的方块/物品/配方/战利品/标签/模型/材质。\n");
            readme.append("- `src/lib.rs`：Rust hooks 骨架；Java 行为（GUI、AI、网络包等）不会被自动翻译，需要手动补写。\n");
            readme.append("- `PORT.md`：迁移报告、许可证提醒与待办清单。\n");
            readme.append("- 需要本机有 Rust、rustup 与 `cargo horizon-mod`；首次构建会自动拉取 pinned SDK。\n");
            JSONObject rep = new JSONObject();
            try {
                rep.put("id", r.id);
                rep.put("name", r.name);
                rep.put("version", r.version);
                rep.put("loader", meta.loader);
                rep.put("license", meta.license);
                rep.put("authors", new JSONArray(meta.authors));
                rep.put("dependencies", new JSONArray(meta.deps));
                rep.put("blocks", r.blocks);
                rep.put("items", r.items);
                rep.put("recipes", r.recipes);
                rep.put("loot_tables", r.lootTables);
                rep.put("tags", r.tags);
                rep.put("textures", r.textures);
                rep.put("models", r.models);
                rep.put("java_classes", r.classes);
                rep.put("mixins", r.mixins);
                rep.put("rust_scaffold", true);
                rep.put("behaviour_translated", false);
            } catch (Exception ignored) {}
            putZipText(zos, "Cargo.toml", cargo);
            putZipText(zos, ".gitignore", ".horizon/\ntarget/\nmod.wasm\n");
            putZipText(zos, "horizon-mod.toml", manifest);
            putZipText(zos, "src/lib.rs", lib.toString());
            putZipText(zos, "PORT.md", port.toString());
            putZipText(zos, "README.md", readme.toString());
            putZipText(zos, "conversion-report.json", rep.toString(2));
            for (Map.Entry<String, byte[]> e : hmodEntries.entrySet()) {
                String k = e.getKey();
                if (e.getValue() == null) continue;
                if (!(k.startsWith("assets/") || k.startsWith("data/") || "icon.png".equals(k))) continue;
                ZipEntry ze = new ZipEntry(k);
                zos.putNextEntry(ze);
                zos.write(e.getValue());
                zos.closeEntry();
            }
        } finally {
            zos.close();
        }
    }

    private static void putZipText(ZipOutputStream zos, String path, String text) throws Exception {
        zos.putNextEntry(new ZipEntry(path));
        zos.write(text.getBytes(UTF8));
        zos.closeEntry();
    }

    private static String joinList(List<String> list) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < list.size(); i++) {
            if (i > 0) sb.append(", ");
            sb.append(list.get(i));
        }
        return sb.toString();
    }

    private static void writeHmod(File file, String manifest, Map<String, byte[]> entries) throws Exception {
        ZipOutputStream zos = new ZipOutputStream(new FileOutputStream(file));
        try {
            zos.putNextEntry(new ZipEntry("horizon-mod.toml"));
            zos.write(manifest.getBytes(UTF8));
            zos.closeEntry();
            for (Map.Entry<String, byte[]> e : entries.entrySet()) {
                if ("horizon-mod.toml".equals(e.getKey())) continue;
                if (e.getValue() == null) continue;
                ZipEntry ze = new ZipEntry(e.getKey());
                zos.putNextEntry(ze);
                zos.write(e.getValue());
                zos.closeEntry();
            }
        } finally {
            zos.close();
        }
    }
    private static String tomlEsc(String s) {
        if (s == null) return "";
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '\\': sb.append("\\\\"); break;
                case '"': sb.append("\\\""); break;
                case '\n': sb.append("\\n"); break;
                case '\r': sb.append("\\r"); break;
                case '\t': sb.append("\\t"); break;
                default:
                    if (c < 0x20) sb.append(' ');
                    else sb.append(c);
            }
        }
        return sb.toString();
    }

    private static String sanitizeModId(String raw) {
        if (raw == null) return "";
        String s = raw.toLowerCase(Locale.ROOT).trim();
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if ((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_') sb.append(c);
            else sb.append('_');
        }
        String out = sb.toString();
        while (out.contains("__")) out = out.replace("__", "_");
        while (out.startsWith("_")) out = out.substring(1);
        while (out.endsWith("_")) out = out.substring(0, out.length() - 1);
        if (out.isEmpty()) out = "java_mod";
        if (out.length() > 64) out = out.substring(0, 64);
        if (Character.isDigit(out.charAt(0))) out = "mod_" + out;
        return out;
    }

    private static String sanitizeNs(String raw) {
        if (raw == null || raw.trim().isEmpty()) return "";
        return raw.toLowerCase(Locale.ROOT).trim();
    }

    private static String readText(ZipFile zip, String path) {
        try {
            ZipEntry e = zip.getEntry(path);
            if (e == null) return null;
            return new String(readEntry(zip, path), UTF8);
        } catch (Exception e) {
            return null;
        }
    }

    private static byte[] readEntry(ZipFile zip, String path) throws Exception {
        InputStream in = zip.getInputStream(zip.getEntry(path));
        try {
            ByteArrayOutputStream bo = new ByteArrayOutputStream();
            byte[] buf = new byte[16384];
            int n;
            while ((n = in.read(buf)) > 0) bo.write(buf, 0, n);
            return bo.toByteArray();
        } finally {
            in.close();
        }
    }

    private static void copyFile(File src, File dst) throws Exception {
        FileInputStream in = new FileInputStream(src);
        FileOutputStream out = new FileOutputStream(dst);
        try {
            byte[] buf = new byte[32768];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
        } finally {
            try { in.close(); } catch (Exception ignored) {}
            try { out.close(); } catch (Exception ignored) {}
        }
    }

    private static String baseName(String path) {
        int i = path.lastIndexOf('/');
        return i >= 0 ? path.substring(i + 1) : path;
    }

    private static String stripExt(String name) {
        int i = name.lastIndexOf('.');
        return i > 0 ? name.substring(0, i) : name;
    }

    private static String prettyName(String id) {
        String[] parts = id.replace('/', '_').split("_");
        StringBuilder sb = new StringBuilder();
        for (String p : parts) {
            if (p.isEmpty()) continue;
            if (sb.length() > 0) sb.append(' ');
            sb.append(Character.toUpperCase(p.charAt(0)));
            if (p.length() > 1) sb.append(p.substring(1));
        }
        return sb.length() == 0 ? id : sb.toString();
    }
}