from scene_file import save

if __name__ == "__main__":
    save("grass-parallax", lambda x, z: [(31, 32, "grass")], 16, 16,
         [8, 33.15, 17.25, 0.24, -0.48], preview=True)
