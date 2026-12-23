from apply_phase6_patches import patch_once

patch_once(
    "src/graphics/renderer.h",
    "#include <memory>",
    "#include <cstdint>",
    "#include <cstdint>\n#include <memory>",
)

patch_once(
    "src/graphics/renderer.h",
    "void set_sprite_smoothing",
    """    void clear_textures();""",
    """    void clear_textures();
    void set_sprite_smoothing(bool enabled);
    bool is_sprite_smoothing_enabled() const { return m_sprite_smoothing; }""",
)

patch_once(
    "src/graphics/renderer.h",
    "struct sprite_texture_t",
    """    std::string normalize_path(const std::string& path) const;""",
    """    std::string normalize_path(const std::string& path) const;
    SDL_Texture* create_texture(const std::string& path, bool color_key,
                                int cell_w = 0, int cell_h = 0) const;
    SDL_Texture* load_sprite_texture(const file_t& file, int sheet);

    struct sprite_texture_t {
        int cell_w;
        int cell_h;
        std::unique_ptr<SDL_Texture, decltype(&SDL_DestroyTexture)> texture;
    };
    std::unordered_map<std::string, std::vector<sprite_texture_t>> m_sprite_textures;
    bool m_sprite_smoothing{true};""",
)

patch_once(
    "src/graphics/renderer.cpp",
    "void renderer_t::set_sprite_smoothing",
    """void renderer_t::clear_textures() {
    for (auto& pair : m_textures) {""",
    """void renderer_t::set_sprite_smoothing(bool enabled) {
    if (enabled == m_sprite_smoothing) return;
    m_sprite_smoothing = enabled;
    m_sprite_textures.clear();
    m_texture_paths.clear();
}

void renderer_t::clear_textures() {
    m_sprite_textures.clear();
    for (auto& pair : m_textures) {""",
)

patch_once(
    "src/graphics/renderer.cpp",
    "SDL_Surface* smooth_sprite_edges",
    """// VERIFIED: LF2 0x0043ee50
SDL_Texture* renderer_t::load_texture""",
    """namespace {

// Retain the source silhouette in the high alpha bit while transferring 1/8
// coverage from the solid sample to the clear sample along continuous diagonals.
bool solid_sprite_sample(Uint32 pixel) {
    return (pixel & 0x80000000U) != 0;
}

SDL_Surface* smooth_sprite_edges(SDL_Surface* source, int cell_w, int cell_h) {
    if (cell_w < 3 || cell_h < 3 || cell_w > source->w || cell_h > source->h ||
        source->format->Amask != 0) return nullptr;

    SDL_Surface* surface = SDL_ConvertSurfaceFormat(source, SDL_PIXELFORMAT_ARGB8888, 0);
    if (!surface) return nullptr;
    if (SDL_LockSurface(surface) != 0) {
        SDL_FreeSurface(surface);
        return nullptr;
    }

    auto* pixels = static_cast<Uint32*>(surface->pixels);
    const int stride = surface->pitch / sizeof(Uint32);
    constexpr Uint32 rgb_mask = 0x00ffffffU;
    for (int y = 0; y < surface->h; ++y) {
        Uint32* row = pixels + y * stride;
        for (int x = 0; x < surface->w; ++x) {
            const Uint32 rgb = row[x] & rgb_mask;
            row[x] = rgb ? (0xff000000U | rgb) : 0;
        }
    }

    // Sample within one frame at a time, excluding the separator gutter.
    for (int top = 0; top <= surface->h - cell_h; top += cell_h + 1) {
        for (int left = 0; left <= surface->w - cell_w; left += cell_w + 1) {
            for (int y = top + 1; y < top + cell_h - 1; ++y) {
                for (int x = left + 1; x < left + cell_w - 1; ++x) {
                    Uint32* pixel = pixels + y * stride + x;
                    const bool center = solid_sprite_sample(*pixel);
                    const bool left_is_solid = solid_sprite_sample(pixel[-1]);
                    if (left_is_solid == solid_sprite_sample(pixel[1])) continue;
                    const bool above_is_solid = solid_sprite_sample(pixel[-stride]);
                    if (above_is_solid == solid_sprite_sample(pixel[stride])) continue;

                    const int dx = left_is_solid != center ? -1 : 1;
                    const int dy = above_is_solid != center ? -stride : stride;
                    if (solid_sprite_sample(pixel[dx + dy]) == center ||
                        solid_sprite_sample(pixel[-dx + dy]) != center ||
                        solid_sprite_sample(pixel[dx - dy]) != center ||
                        solid_sprite_sample(pixel[-dx - dy]) != center) continue;

                    if (center) {
                        *pixel = 0xdf000000U | (*pixel & rgb_mask);
                    } else {
                        // Average each straight RGB channel without carry into the next.
                        const Uint32 a = pixel[dx];
                        const Uint32 b = pixel[dy];
                        const Uint32 rgb = ((a & 0x00fefefeU) >> 1) +
                                           ((b & 0x00fefefeU) >> 1) +
                                           (a & b & 0x00010101U);
                        *pixel = 0x20000000U | rgb;
                    }
                }
            }
        }
    }
    SDL_UnlockSurface(surface);
    SDL_SetSurfaceBlendMode(surface, SDL_BLENDMODE_BLEND);
    return surface;
}

} // namespace

// VERIFIED: LF2 0x0043ee50
SDL_Texture* renderer_t::load_texture""",
)

patch_once(
    "src/graphics/renderer.cpp",
    "SDL_Texture* renderer_t::create_texture",
    """    SDL_Surface* surface = load_bitmap_surface(path);
    if (!surface) {
        return nullptr;
    }

    // Convert indexed / 1bpp / 16bpp surfaces to RGB24""",
    """    SDL_Texture* texture = create_texture(path, color_key);
    if (texture) {
        m_textures[norm] = texture;
        m_texture_paths[path] = norm;
    }
    return texture;
}

SDL_Texture* renderer_t::load_sprite_texture(const file_t& file, int sheet) {
    const std::string path = file.bmp_paths[sheet];
    if (!m_renderer || path.empty()) return nullptr;

    const std::string norm = normalize_path(path);
    const int cell_w = m_sprite_smoothing ? file.sheet_w[sheet] : 0;
    const int cell_h = m_sprite_smoothing ? file.sheet_h[sheet] : 0;
    auto existing = m_sprite_textures.find(norm);
    if (existing != m_sprite_textures.end()) {
        for (const auto& variant : existing->second) {
            if (variant.cell_w == cell_w && variant.cell_h == cell_h) {
                m_texture_paths.try_emplace(path, norm);
                return variant.texture.get();
            }
        }
    }

    SDL_Texture* texture = create_texture(path, true, cell_w, cell_h);
    if (texture) {
        sprite_texture_t variant{cell_w, cell_h, {texture, SDL_DestroyTexture}};
        m_sprite_textures[norm].push_back(std::move(variant));
        m_texture_paths[path] = norm;
    }
    return texture;
}

SDL_Texture* renderer_t::create_texture(const std::string& path, bool color_key,
                                        int cell_w, int cell_h) const {
    SDL_Surface* surface = load_bitmap_surface(path);
    if (!surface) return nullptr;

    if (color_key && cell_w > 0 && cell_h > 0) {
        if (SDL_Surface* smoothed = smooth_sprite_edges(surface, cell_w, cell_h)) {
            SDL_Texture* texture = SDL_CreateTextureFromSurface(m_renderer, smoothed);
            SDL_FreeSurface(smoothed);
            if (texture) {
                SDL_FreeSurface(surface);
                return texture;
            }
        }
    }

    // Convert indexed / 1bpp / 16bpp surfaces to RGB24""",
)

patch_once(
    "src/graphics/renderer.cpp",
    "SDL_FreeSurface(surface);\n    return texture;\n}",
    """    SDL_FreeSurface(surface);

    if (texture) {
        m_textures[norm] = texture;
        m_texture_paths[path] = norm;
    }

    return texture;
}

SDL_Texture* renderer_t::get_texture""",
    """    SDL_FreeSurface(surface);
    return texture;
}

SDL_Texture* renderer_t::get_texture""",
)

patch_once(
    "src/graphics/renderer.cpp",
    "m_sprite_textures.erase(norm)",
    """    if (it == m_textures.end()) {
        return false;
    }
    if (it->second) {
        SDL_DestroyTexture(it->second);
    }
    m_textures.erase(it);
    m_texture_paths.clear();
    return true;""",
    """    const bool released_sprite = m_sprite_textures.erase(norm) != 0;
    if (it != m_textures.end()) {
        SDL_DestroyTexture(it->second);
        m_textures.erase(it);
    } else if (!released_sprite) {
        return false;
    }
    m_texture_paths.clear();
    return true;""",
)

patch_once(
    "src/graphics/renderer.cpp",
    "variants->second.front().texture.get()",
    """    return nullptr;
}

// VERIFIED: LF2 0x0043ef50
bool renderer_t::release_texture""",
    """    auto variants = m_sprite_textures.find(norm);
    return variants == m_sprite_textures.end() ? nullptr : variants->second.front().texture.get();
}

// VERIFIED: LF2 0x0043ef50
bool renderer_t::release_texture""",
)

patch_once(
    "src/graphics/renderer.cpp",
    "load_sprite_texture(*file, sheet_idx)",
    """    std::string path = file->bmp_paths[sheet_idx];
    SDL_Texture* tex = load_texture(path, true);""",
    """    SDL_Texture* tex = load_sprite_texture(*file, sheet_idx);""",
)

patch_once(
    "src/graphics/renderer.cpp",
    "load_sprite_texture(*file, sheet)",
    """            return load_texture(file->bmp_paths[sheet], true);""",
    """            return load_sprite_texture(*file, sheet);""",
)

patch_once(
    "src/app/app.h",
    "set_web_sprite_smoothing",
    """    void set_web_master_volume(int pct);""",
    """    void set_web_master_volume(int pct);
    void set_web_sprite_smoothing(bool enabled) { m_graphics.set_sprite_smoothing(enabled); }
    bool is_web_sprite_smoothing_enabled() const { return m_graphics.is_sprite_smoothing_enabled(); }""",
)

patch_once(
    "src/app/main_web.cpp",
    "void lf2_web_set_sprite_smoothing",
    """EMSCRIPTEN_KEEPALIVE void lf2_web_set_edition_index(int idx) {""",
    """EMSCRIPTEN_KEEPALIVE void lf2_web_set_sprite_smoothing(int enabled) {
    if (g_app) g_app->set_web_sprite_smoothing(enabled != 0);
}

EMSCRIPTEN_KEEPALIVE void lf2_web_set_edition_index(int idx) {""",
)

patch_once(
    "src/app/main_web.cpp",
    "g_app->is_web_sprite_smoothing_enabled()",
    r'''    ss << "\"masterVol\":" << g_app->get_web_master_volume() << ",";''',
    r'''    ss << "\"spriteSmoothing\":" << (g_app->is_web_sprite_smoothing_enabled() ? "true" : "false") << ",";
    ss << "\"masterVol\":" << g_app->get_web_master_volume() << ",";''',
)
