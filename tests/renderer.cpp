// Exercise the patched renderer in Node with synthetic, in-memory BMPs.
#include "graphics/renderer.h"
#include "core/global.h"
#include <cassert>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <filesystem>

static constexpr Uint32 red = 0xff0000;
static constexpr Uint32 green = 0x00ff00;
static constexpr Uint32 blue = 0x0000ff;

static void make_sheet(const char* name, int w, int h, Uint32 color) {
    SDL_Surface* sheet = SDL_CreateRGBSurfaceWithFormat(0, w, h, 32, SDL_PIXELFORMAT_RGB888);
    assert(sheet);
    SDL_FillRect(sheet, nullptr, color);
    assert(SDL_SaveBMP(sheet, name) == 0);
    SDL_FreeSurface(sheet);
}

static Uint32 sample(SDL_Surface* screen, int x, int y) {
    const auto* pixels = static_cast<const Uint32*>(screen->pixels);
    return pixels[y * screen->pitch / sizeof(Uint32) + x] & 0xffffff;
}

static void make_edge_sheet(const char* name, int depth) {
    const Uint32 format = depth == 8 ? SDL_PIXELFORMAT_INDEX8 : SDL_PIXELFORMAT_RGB24;
    SDL_Surface* sheet = SDL_CreateRGBSurfaceWithFormat(0, 23, 11, depth, format);
    assert(sheet);
    if (depth == 8) {
        const SDL_Color colors[] = {
            {0, 0, 0, 255}, {255, 0, 0, 255}, {0, 255, 0, 255}, {255, 0, 255, 255}, {4, 4, 4, 255},
        };
        assert(SDL_SetPaletteColors(sheet->format->palette, colors, 0, 5) == 0);
    }
    auto fill = [&](SDL_Rect rect, Uint8 r, Uint8 g, Uint8 b) {
        assert(SDL_FillRect(sheet, &rect, SDL_MapRGB(sheet->format, r, g, b)) == 0);
    };
    fill({0, 0, 23, 11}, 0, 0, 0);
    for (int y = 0; y <= 7; ++y) {
        fill({7 - y, y, 4 + y, 1}, 255, 0, 0);
    }
    fill({0, 8, 11, 3}, 255, 0, 0);
    fill({1, 1, 2, 1}, 4, 4, 4);
    fill({11, 0, 1, 11}, 255, 0, 255);
    fill({12, 0, 11, 11}, 0, 255, 0);
    assert(SDL_SaveBMP(sheet, name) == 0);
    SDL_FreeSurface(sheet);
}

static void check_edges(lf2::renderer_t& renderer, SDL_Renderer* device, SDL_Surface* screen) {
    auto file = std::make_unique<lf2::file_t>();
    file->bmp_count = 1;
    file->frames[0].present = 1;
    file->sheet_w[0] = file->sheet_h[0] = 11;
    file->sheet_row[0] = 2;
    file->sheet_col[0] = 1;
    lf2::object_t obj{};
    obj.x = 15;
    obj.z = 3;

    auto check_blend = [](Uint32 value, int r, int b) {
        // SDL's software renderers can round each channel down by a level.
        assert(std::abs(static_cast<int>((value >> 16) & 0xff) - r) <= 2);
        assert((value & 0x00ff00) == 0);
        assert(std::abs(static_cast<int>(value & 0xff) - b) <= 2);
    };
    for (int depth : {8, 24}) {
        const char* name = depth == 8 ? "edge8.bmp" : "edge24.bmp";
        make_edge_sheet(name, depth);
        std::strcpy(file->bmp_paths[0], name);
        // Load the same path as an ordinary texture before drawing it as a sprite.
        SDL_Texture* ordinary = renderer.load_texture(name, false);
        assert(ordinary);
        for (bool enabled : {true, false, true}) {
            renderer.set_sprite_smoothing(enabled);
            assert(renderer.is_sprite_smoothing_enabled() == enabled);
            for (bool flip : {false, true}) {
                file->frames[0].pic = 0;
                obj.facing = flip ? lf2::FACING_LEFT : lf2::FACING_RIGHT;
                SDL_FillRect(screen, nullptr, blue);
                if (flip) {
                    renderer.draw_frame(file.get(), 0, obj.x, 0, obj.z, obj.facing, 0, 0);
                } else {
                    renderer.draw_character(file.get(), &obj, 0, 0);
                }
                SDL_RenderPresent(device);

                const int first_x = flip ? obj.x - 1 : obj.x;
                auto rendered = [&](int x, int y) {
                    return sample(screen, first_x + (flip ? -x : x), obj.z + y);
                };
                if (enabled) {
                    check_blend(rendered(3, 3), 32, 223);
                    check_blend(rendered(3, 4), 223, 32);
                } else {
                    assert(rendered(3, 3) == blue);
                    assert(rendered(3, 4) == red);
                }
                assert(rendered(2, 1) == 0x040404);
                assert(rendered(3, 5) == red);
                assert(rendered(10, 0) == red);
                assert(rendered(11, 0) == blue);

                file->frames[0].pic = 1;
                SDL_FillRect(screen, nullptr, blue);
                renderer.draw_character(file.get(), &obj, 0, 0);
                SDL_RenderPresent(device);
                assert(rendered(0, 0) == green);
                assert(rendered(10, 10) == green);
            }
            assert(renderer.get_texture(name) == ordinary);
        }
        assert(renderer.release_texture(name));
        assert(renderer.get_texture(name) == nullptr);
        assert(std::remove(name) == 0);
    }
}

int main() {
    SDL_Surface* screen = SDL_CreateRGBSurfaceWithFormat(0, 32, 32, 32, SDL_PIXELFORMAT_RGB888);
    assert(screen);
    SDL_Renderer* device = SDL_CreateSoftwareRenderer(screen);
    assert(device);
    {
        lf2::renderer_t renderer(device);
        auto file = std::make_unique<lf2::file_t>();
        file->bmp_count = 2;
        file->frames[0].present = 1;
        file->sheet_start[1] = 140;
        for (int i = 0; i < 2; ++i) {
            file->sheet_w[i] = file->sheet_h[i] = 7;
            file->sheet_row[i] = file->sheet_col[i] = 2;
        }
        std::strcpy(file->bmp_paths[0], "base.bmp");
        std::strcpy(file->bmp_paths[1], "alt.bmp");
        // Two 7x7 cells separated by a 1px gutter. The alternate only has one row.
        make_sheet("base.bmp", 15, 15, red);
        make_sheet("alt.bmp", 15, 7, green);
        lf2::object_t obj{};
        obj.x = obj.z = 12;
        auto check = [&](int pic, int offset, Uint32 color) {
            obj.pic_no_gain = offset;
            file->frames[0].pic = pic;
            for (int facing : {0, 1}) {
                obj.facing = facing;
                SDL_FillRect(screen, nullptr, 0);
                renderer.draw_character(file.get(), &obj, 0, 0);
                SDL_RenderPresent(device);
                const int x = obj.x + (facing ? -4 : 3);
                const Uint32 actual = sample(screen, x, 15);
                if (actual != color) {
                    std::fprintf(stderr, "pic=%d offset=%d facing=%d expected=%06x actual=%06x\n",
                                 pic, offset, facing, color, actual);
                    std::abort();
                }
            }
        };
        check(1, 0, red);
        check(1, 140, green);  // Last valid column, exactly flush with the texture edge.
        check(2, 140, red);    // Declared row is outside the texture.
        check(1, 280, red);    // No declared alternate.
        check(999, 140, 0);    // Invisible sentinel.
        assert(renderer.release_texture("alt.bmp"));
        make_sheet("alt.bmp", 14, 15, blue);
        check(1, 140, red);    // Partial column.
        check(2, 140, blue);
        renderer.clear_textures();
        assert(std::remove("alt.bmp") == 0);
        check(0, 140, red);    // Missing alternate.

        // A UI alias can change between editions or when a layer is unloaded.
        std::filesystem::create_directories("data/ui");
        make_sheet("data/ui/alt.bmp", 15, 15, green);
        check(0, 140, green);
        const SDL_Texture* ui_alias = renderer.get_texture("data/ui/alt.bmp");
        assert(ui_alias && ui_alias == renderer.get_texture("data\\ui\\alt.bmp"));
#ifdef __EMSCRIPTEN__
        assert(ui_alias == renderer.get_texture("ALT.bmp"));
#endif
        assert(renderer.release_texture("data/ui/alt.bmp"));
        make_sheet("alt.bmp", 15, 15, blue);
        check(0, 140, blue);
        const SDL_Texture* direct_alias = renderer.get_texture("alt.bmp");
        assert(direct_alias && direct_alias == renderer.get_texture("./alt.bmp"));
#ifdef __EMSCRIPTEN__
        assert(direct_alias == renderer.get_texture("ALT.bmp"));
#endif
        renderer.clear_textures();
        assert(std::remove("alt.bmp") == 0);
        check(0, 140, green);
        check_edges(renderer, device, screen);

        // Both candidates fit the BMP. Only the repeated 130-cell bank should
        // retain the same row. A distinct alternate must keep its own pixels.
        renderer.clear_textures();
        SDL_Surface* bank = SDL_CreateRGBSurfaceWithFormat(0, 79, 15, 32, SDL_PIXELFORMAT_RGB888);
        assert(bank);
        SDL_FillRect(bank, nullptr, red);
        SDL_Rect bottom{0, 8, 79, 7};
        SDL_FillRect(bank, &bottom, blue);
        assert(SDL_SaveBMP(bank, "bank.bmp") == 0);
        SDL_FreeSurface(bank);
        for (int i = 0; i < 2; ++i) {
            file->sheet_start[i] = 280 + i * 130;
            file->sheet_row[i] = 10;
            std::strcpy(file->bmp_paths[i], "bank.bmp");
        }
        check(280, 0, red);
        check(280, 140, red);
        check(290, 140, blue);
        make_sheet("unique.bmp", 79, 15, green);
        std::strcpy(file->bmp_paths[1], "unique.bmp");
        check(280, 140, green);
        renderer.clear_textures();
        assert(std::remove("bank.bmp") == 0);
        assert(std::remove("unique.bmp") == 0);

        // A stage enemy may be outside the eight player HUD slots.
        lf2::global_t world{};
        world.objects[20] = &obj;
        world.is_object_exists[20] = 1;
        obj.file = file.get();
        obj.team = 5;
        obj.x = 100;
        obj.z = 195;
        obj.max_hp = 500;
        obj.hp = 250;
        file->type = lf2::TYPE_CHARACTER;
        file->frames[0].pic = 0;
        auto visible = [&] { return renderer.opponent_hp(world, 1, 0, 0, 794, 550); };
        auto bars = visible();
        assert(bars.size() == 1 && bars[0].slot == 20 && bars[0].width == 23);
        bars[0].x = bars[0].y = 0;
        renderer.draw_opponent_hp(bars);
        SDL_RenderPresent(device);
        assert(sample(screen, 23, 13) == 0xfa5458);
        assert(sample(screen, 24, 13) != 0xfa5458);
        obj.hp = 1;
        assert(visible().front().width == 1);
        obj.team = 1;
        assert(visible().empty());
        obj.team = 5;
        obj.hp = 0;
        assert(visible().empty());
        obj.hp = 500;
        file->frames[0].pic = 999;
        assert(visible().empty());
        file->frames[0].pic = 0;
        file->type = lf2::TYPE_HEAVY_WEAPON;
        assert(visible().empty());
    }
    SDL_DestroyRenderer(device);
    SDL_FreeSurface(screen);
    std::puts("Renderer checks passed");
}
