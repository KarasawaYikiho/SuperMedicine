"use strict";
(() => {
    const root = document.documentElement;
    const desktop = root.dataset.desktop === "true";
    const field = key => document.getElementById("appearance-" + key);
    const scheme = globalThis.matchMedia?.("(prefers-color-scheme: dark)");
    const defaults = { mode: "system", accent: "", background: "", opacity: 32, image: "", glass: true, motion: true, fold: true };
    const isColor = color => typeof color === "string" && /^#[0-9a-f]{6}$/i.test(color);
    const isImage = url => typeof url === "string" && url.length <= 1500000 &&
        /^data:image\/jpeg;base64,\/9j\/[A-Za-z0-9+/]+=*$/.test(url);
    let preferences = { ...defaults };
    let generation = 0;
    let saving = Promise.resolve();
    let savedImage = "";
    function restore(data) {
        if (!data) return;
        preferences = {
            mode: ["light", "dark", "system"].includes(data.mode) ? data.mode : "system",
            accent: isColor(data.accent) ? data.accent : "",
            background: isColor(data.background) ? data.background : "",
            opacity: Number.isInteger(data.opacity) && data.opacity >= 0 && data.opacity <= 100
                ? data.opacity : defaults.opacity,
            glass: data.glass !== false, motion: data.motion !== false, fold: data.fold !== false,
            image: isImage(data.image) ? data.image : ""
        };
        savedImage = preferences.image;
    }
    // A desktop WebView has a fresh loopback port on each launch. Only that
    // runtime has the local preferences endpoint. Browser images stay in IndexedDB.
    async function store(value) {
        if (desktop) {
            const body = value && { ...value };
            if (body && body.image === savedImage) delete body.image;
            const response = await fetch("/api/v1/settings/appearance", {
                method: value ? "POST" : "GET", redirect: "error", cache: "no-store",
                headers: { "Content-Type": "application/json", "X-SuperMedicine": "1" },
                body: JSON.stringify(body)
            });
            if (!response.ok) throw new Error("appearance");
            if (value) savedImage = value.image;
            return response.json();
        }
        return new Promise((resolve, reject) => {
            const open = indexedDB.open("SuperMedicineAppearance", 1);
            open.onupgradeneeded = () => open.result.createObjectStore("preferences");
            open.onerror = open.onblocked = () => reject(new Error("storage"));
            open.onsuccess = () => {
                const db = open.result;
                try {
                    const tx = db.transaction("preferences", value ? "readwrite" : "readonly");
                    const table = tx.objectStore("preferences");
                    const request = value ? table.put(value, "appearance") : table.get("appearance");
                    tx.oncomplete = () => resolve(request.result);
                    tx.onabort = () => reject(tx.error);
                } catch (error) {
                    reject(error);
                } finally { db.close(); }
            };
        });
    }
    function mix(first, last, ratio) {
        return "#" + [1, 3, 5].map(i => {
            const channel = color => parseInt(color.slice(i, i + 2), 16);
            return Math.round(channel(first) * (1 - ratio) + channel(last) * ratio)
                .toString(16).padStart(2, "0");
        }).join("");
    }
    function luminance(color) {
        return [1, 3, 5].reduce((sum, offset, i) => {
            const v = parseInt(color.slice(offset, offset + 2), 16) / 255;
            const linear = v <= 0.04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4;
            return sum + linear * [.2126, .7152, .0722][i];
        }, 0);
    }
    function palette(dark, color) {
        for (const key of ["accent", "hover", "accent-ink", "tint", "banner", "curve"]) {
            root.style.removeProperty("--" + key);
        }
        if (!color) return;
        const foreground = dark ? "#ffffff" : "#000000";
        const surface = dark ? "#182222" : "#ffffff";
        // Keep the selected hue usable as a link and as a filled button.
        let accent = color;
        for (let i = 1; i <= 20 && (dark ? luminance(accent) < .40 : luminance(accent) > .13); i++) {
            accent = mix(color, foreground, i / 20);
        }
        const colors = { accent, hover: mix(accent, foreground, .18),
            "accent-ink": dark ? "#071213" : "#ffffff", curve: accent,
            tint: mix(surface, accent, dark ? .15 : .10), banner: mix(surface, accent, dark ? .1 : .08) };
        for (const [name, value] of Object.entries(colors)) root.style.setProperty("--" + name, value);
    }
    let renderedImage;
    function apply() {
        const { mode, accent, background, opacity, image } = preferences;
        const dark = mode === "system" ? !!scheme?.matches : mode === "dark";
        root.dataset.theme = dark ? "dark" : "light";
        root.toggleAttribute("data-solid", !preferences.glass);
        root.toggleAttribute("data-still", !preferences.motion);
        root.toggleAttribute("data-expanded", !preferences.fold);
        palette(dark, accent);
        root.style.setProperty("--wall-base", background || "var(--bg)");
        if (renderedImage !== image) {
            root.style.setProperty("--wall-image", image ? 'url("' + image + '")' : "none");
            renderedImage = image;
        }
        root.style.setProperty("--wall-opacity", String(opacity / 100));
        root.toggleAttribute("data-wall", !!(background || image) && opacity > 0);
        const base = dark ? "#101717" : "#f7f8f8";
        document.querySelector('meta[name="theme-color"]')?.setAttribute("content", base);
        if (!field("mode")) return;
        for (const name of ["glass", "motion", "fold"]) field(name).checked = preferences[name];
        field("mode").value = mode;
        field("accent").value = accent || (dark ? "#7ad7be" : "#10685e");
        field("background").value = background || base;
        field("auto").hidden = !background;
        field("choose").textContent = image ? "更换图片" : "选择图片";
        field("remove").hidden = !image;
        field("custom").hidden = !background && !image;
        field("opacity").value = String(opacity);
        field("value").textContent = opacity + "%";
        for (const button of document.querySelectorAll("[data-accent]")) {
            button.setAttribute("aria-pressed", String(button.dataset.accent === accent));
        }
    }
    function status(text) {
        if (field("status")) field("status").textContent = text;
    }
    function update(patch, commit = true) {
        Object.assign(preferences, patch);
        apply();
        if (!commit) return;
        const snapshot = { ...preferences };
        status("");
        saving = saving.then(() => store(snapshot)).catch(() => status("无法保存外观，当前页面仍可使用。"));
    }
    async function picture(file) {
        if (!["image/png", "image/jpeg", "image/webp"].includes(file.type) || file.size > 12582912) {
            throw new Error("请选择 12 MiB 以内的 PNG、JPEG 或 WebP 图片。");
        }
        const header = new Uint8Array(await file.slice(0, 12).arrayBuffer());
        const magic = String.fromCharCode(...header);
        if (!magic.startsWith("\x89PNG\r\n\x1a\n") && !magic.startsWith("\xff\xd8\xff") &&
            !(magic.startsWith("RIFF") && magic.endsWith("WEBP"))) throw new Error();
        const bitmap = await createImageBitmap(file);
        try {
            const canvas = document.createElement("canvas");
            const scale = Math.min(1, 1920 / bitmap.width, 1440 / bitmap.height);
            canvas.width = Math.max(1, Math.round(bitmap.width * scale));
            canvas.height = Math.max(1, Math.round(bitmap.height * scale));
            const ctx = canvas.getContext("2d", { alpha: false });
            ctx.fillStyle = "#ffffff";
            ctx.fillRect(0, 0, canvas.width, canvas.height);
            ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
            for (const quality of [.85, .68, .45]) {
                const url = canvas.toDataURL("image/jpeg", quality);
                if (isImage(url)) return url;
            }
            throw new Error("图片过大，请选择尺寸更小的图片。");
        } finally { bitmap.close(); }
    }
    function install() {
        document.getElementById("theme-switch")?.addEventListener("click", () => {
            update({ mode: root.dataset.theme === "dark" ? "light" : "dark" });
        });
        if (!field("mode")) return;
        for (const name of ["glass", "motion", "fold"]) {
            field(name).addEventListener("change", event => update({ [name]: event.target.checked }));
        }
        field("mode").addEventListener("change", event => update({ mode: event.target.value }));
        for (const button of document.querySelectorAll("[data-accent]")) {
            button.style.backgroundColor = button.dataset.accent || "#10685e";
            button.addEventListener("click", () => update({ accent: button.dataset.accent }));
        }
        for (const key of ["accent", "background", "opacity"]) {
            const control = field(key);
            const change = commit => update({ [key]: key === "opacity" ? Number(control.value) : control.value }, commit);
            control.addEventListener("input", () => change(false));
            control.addEventListener("change", () => change(true));
        }
        field("auto").addEventListener("click", () => update({ background: "" }));
        field("choose").addEventListener("click", () => field("file").click());
        field("remove").addEventListener("click", () => { generation++; update({ image: "" }); });
        field("reset").addEventListener("click", () => { generation++; update(defaults); });
        field("file").addEventListener("change", async event => {
            const file = event.target.files[0];
            if (!file) return;
            event.target.value = "";
            const id = ++generation;
            status("正在处理图片…");
            try {
                const image = await picture(file);
                if (id === generation) update({ image });
            } catch (error) {
                if (id === generation) status(error instanceof Error && error.name === "Error" && error.message ||
                    "无法读取图片，请选择有效的 PNG、JPEG 或 WebP 文件。");
            }
        });
    }
    scheme?.addEventListener("change", () => { if (preferences.mode === "system") apply(); });
    apply();
    store().then(restore).catch(() => status("无法读取本机外观设置。")).finally(() => { apply(); install(); });
})();
