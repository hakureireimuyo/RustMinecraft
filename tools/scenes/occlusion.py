from scene_file import save


def column(x, z):
    if z < 8 and not 64 <= x < 96:
        if 32 <= x < 48:
            return [(0, 32, "stone"), (48, 64, "stone")]
        return [(0, 64, "stone")]
    if (96 <= z < 112 and x % 32 < 16) or (64 <= z < 80 and x % 32 >= 16):
        return [(0, 111, "dirt"), (111, 112, "grass")]
    return [(0, 3, "dirt"), (3, 4, "grass")]


if __name__ == "__main__":
    save("occlusion-test", column, 128, 128, [8, 40, 56, 0, 0], repeat=True)
