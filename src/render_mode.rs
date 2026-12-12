//! 调试渲染模式。
//!
//! 每种模式 = 一条独立的 `RenderPipeline`（同一份顶点布局，不同的
//! 片元入口 / 光栅化状态）。这样可以**切换着色器而不动几何**，
//! 用来看清楚某一步优化到底做了什么：
//!
//! | 模式 | 看什么 |
//! |---|---|
//! | `Textured`  | 贴图、暖色日照、太阳投影、冷色天光、AO 和远景雾 |
//! | `Solid`     | 纯几何（只保留面明暗），排除贴图干扰 |
//! | `Wireframe` | 线框 —— **直接看到贪心合并出的四边形** |
//! | `Ao`        | 只有 AO 灰度，检查遮蔽计算是否正确 |
//! | `Normal`    | 法线方向（rgb = n*0.5+0.5），检查绕序/朝向 |
//! | `QuadArea`  | 按四边形面积着色，合并得越大越暖 |
//! | `ChunkColor`| 每个区块一个随机色，看区块边界与剔除效果 |

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[repr(usize)]
pub enum RenderMode {
    Textured = 0,
    Solid = 1,
    Wireframe = 2,
    Ao = 3,
    Normal = 4,
    QuadArea = 5,
    ChunkColor = 6,
}

impl RenderMode {
    pub const ALL: [Self; 7] = [
        Self::Textured,
        Self::Solid,
        Self::Wireframe,
        Self::Ao,
        Self::Normal,
        Self::QuadArea,
        Self::ChunkColor,
    ];

    pub fn next(self) -> Self {
        let i = self as usize;
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let i = self as usize;
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(i: usize) -> Option<Self> {
        Self::ALL.get(i).copied()
    }

    /// HUD 上显示的一句话说明（字体只支持大写字母）
    pub fn hint(self) -> &'static str {
        match self {
            Self::Textured => "FINAL RESULT",
            Self::Solid => "GEOMETRY ONLY",
            Self::Wireframe => "MERGED QUADS",
            Self::Ao => "AMBIENT OCCLUSION",
            Self::Normal => "FACE NORMALS",
            Self::QuadArea => "QUAD AREA HEATMAP",
            Self::ChunkColor => "CHUNK BOUNDARIES",
        }
    }

    /// F3 面板上显示的名字（字体只支持大写字母）
    pub fn name(self) -> &'static str {
        match self {
            Self::Textured => "TEXTURED",
            Self::Solid => "SOLID",
            Self::Wireframe => "WIREFRAME",
            Self::Ao => "AO",
            Self::Normal => "NORMAL",
            Self::QuadArea => "QUAD AREA",
            Self::ChunkColor => "CHUNK COLOR",
        }
    }

    /// WGSL 里的片元入口函数名
    pub fn entry_point(self) -> &'static str {
        match self {
            Self::Textured => "fs_textured",
            Self::Solid => "fs_solid",
            Self::Wireframe => "fs_solid",
            Self::Ao => "fs_ao",
            Self::Normal => "fs_normal",
            Self::QuadArea => "fs_quad_area",
            Self::ChunkColor => "fs_chunk_color",
        }
    }

    pub fn is_wireframe(self) -> bool {
        matches!(self, Self::Wireframe)
    }
}
