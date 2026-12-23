// Exercise the patched renderer in Node with synthetic, in-memory BMPs.
#include "graphics/renderer.h"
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
                const auto pixels = static_cast<Uint32*>(screen->pixels);
                const Uint32 actual = pixels[15 * screen->pitch / 4 + x] & 0xffffff;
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
        assert(renderer.load_texture("ALT.bmp") == renderer.get_texture("data/ui/alt.bmp"));
        assert(renderer.release_texture("data/ui/alt.bmp"));
        make_sheet("alt.bmp", 15, 15, blue);
        check(0, 140, blue);
        assert(renderer.load_texture("ALT.bmp") == renderer.get_texture("alt.bmp"));
        renderer.clear_textures();
        assert(std::remove("alt.bmp") == 0);
        check(0, 140, green);
    }
    SDL_DestroyRenderer(device);
    SDL_FreeSurface(screen);
    std::puts("Renderer checks passed");
}
