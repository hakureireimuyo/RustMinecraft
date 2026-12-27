"""A pair of identical doors crossing the y=15/16 section boundary."""
from scene_file import save


def column(x, z):
    floor = [(0, 15, "limestone" if 6 <= x <= 10 and 5 <= z <= 13 else "grass")]
    if z == 8 and 6 <= x <= 10:
        if x in (7, 9):
            opened = "true" if x == 9 else "false"
            return floor + [(15, 17, f"door[facing=south,open={opened}]"), (17, 18, "jungle_log")]
        return floor + [(15, 18, "jungle_log")]
    if (x, z) == (8, 9):
        return floor + [(16, 17, "torch[lit=true,mount=north]")]
    if z == 5 and x in (7, 9):
        return floor + [(15, 16, "furnace[facing=south]")]
    return floor


if __name__ == "__main__":
    save("door-study", column, 17, 17, [8.5, 16.62, 12.5, 0, -0.13])
