"""Reads the resources out of a Windows program without running it."""
from __future__ import annotations

import struct


def pe_resources(pe: bytes, kind: int) -> list[tuple[int | str, bytes]]:
    """All resources of one type (2 is RT_BITMAP, 3 is RT_ICON) with their number or name, each in its
    first language. Empty when this is not a Windows program or it has none."""
    if len(pe) < 0x40 or pe[:2] != b"MZ":
        return []
    pe_off = struct.unpack_from("<I", pe, 0x3C)[0]
    if pe_off + 24 > len(pe) or pe[pe_off:pe_off + 4] != b"PE\x00\x00":
        return []
    _, num_sec, _, _, _, opt_sz, _ = struct.unpack_from("<HHIIIHH", pe, pe_off + 4)
    opt_off = pe_off + 24
    if opt_off + opt_sz > len(pe) or opt_sz < 112:
        return []
    magic = struct.unpack_from("<H", pe, opt_off)[0]
    dd_off = opt_off + (96 if magic == 0x10B else 112 if magic == 0x20B else 0)
    if dd_off == opt_off or dd_off + 24 > opt_off + opt_sz:
        return []
    num_rva = struct.unpack_from("<I", pe, dd_off - 4)[0]
    if num_rva <= 2:
        return []
    rsrc_rva, rsrc_sz = struct.unpack_from("<II", pe, dd_off + 16)
    if not rsrc_rva or not rsrc_sz:
        return []

    sec_off = opt_off + opt_sz
    sections = []
    for i in range(num_sec):
        so = sec_off + i * 40
        if so + 40 > len(pe):
            break
        vsize, vrva, raw_sz, raw_off = struct.unpack_from("<IIII", pe, so + 8)
        sections.append((vrva, max(vsize, raw_sz), raw_off))

    def rva_to_off(rva: int):
        for vrva, span, raw_off in sections:
            if vrva <= rva < vrva + span:
                off = raw_off + (rva - vrva)
                if 0 <= off < len(pe):
                    return off
        return None

    rsrc_base = rva_to_off(rsrc_rva)
    if rsrc_base is None:
        return []

    def dir_entries(off: int):
        if off < 0 or off + 16 > len(pe):
            return []
        n_named, n_id = struct.unpack_from("<HH", pe, off + 12)
        entries = []
        pos = off + 16
        for _ in range(n_named + n_id):
            if pos + 8 > len(pe):
                break
            entries.append(struct.unpack_from("<II", pe, pos))
            pos += 8
        return entries

    out: list[tuple[int | str, bytes]] = []
    for type_id, type_sub in dir_entries(rsrc_base):
        if type_id != kind or not (type_sub & 0x80000000):
            continue
        for name_id, lang_sub in dir_entries(rsrc_base + (type_sub & 0x7FFFFFFF)):
            name: int | str = name_id
            if name_id & 0x80000000:
                str_off = rsrc_base + (name_id & 0x7FFFFFFF)
                if str_off + 2 > len(pe):
                    continue
                n_chars = struct.unpack_from("<H", pe, str_off)[0]
                name = pe[str_off + 2:str_off + 2 + n_chars * 2].decode("utf-16-le", errors="ignore").strip()

            leaf_off = None
            if lang_sub & 0x80000000:
                for _, cand in dir_entries(rsrc_base + (lang_sub & 0x7FFFFFFF)):
                    if not (cand & 0x80000000):
                        leaf_off = cand
                        break
            else:
                leaf_off = lang_sub
            if leaf_off is None or rsrc_base + leaf_off + 16 > len(pe):
                continue
            data_rva, data_sz = struct.unpack_from("<II", pe, rsrc_base + leaf_off)
            data_off = rva_to_off(data_rva)
            if data_off is None or data_off + data_sz > len(pe):
                continue
            out.append((name, pe[data_off:data_off + data_sz]))
    return out
