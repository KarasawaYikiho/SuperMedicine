use super::{Result, UNKNOWN, Value, json};

pub(super) struct Tool {
    pub id: &'static str,
    pub(super) name: &'static str,
    category: &'static str,
    description: &'static str,
}

macro_rules! catalog {
    ($($category:literal => [$(($id:literal, $name:literal, $description:literal)),* $(,)?]),* $(,)?) => {
        pub(super) static TOOLS:&[Tool]=&[$($(Tool{id:$id,name:$name,category:$category,description:$description},)*)*];
    }
}

catalog! {
    "统计推断" => [
        ("stats.descriptive","描述统计","计算样本量、均值、样本标准差、中位数与极值。"),
        ("stats.ttest","Welch t 检验","比较两个独立样本的均值，报告双侧 p 值、自由度与效应量。"),
        ("stats.anova","单因素方差分析","按独立组输入数据，估计 F 统计量、自由度与 p 值。"),
        ("stats.regression","一元线性回归","对等长的两列观测值估计斜率、截距与决定系数。"),
    ],
    "生存分析" => [
        ("r.survival.km","Kaplan–Meier 曲线","按时间汇总风险集、事件和删失，估计生存概率。事件用 1，删失用 0。"),
        ("r.survival.logrank","对数秩检验（LogRank）","比较两组生存曲线，合并同一时刻的事件与删失。"),
        ("r.survival.cox","Cox 比例风险模型","按列输入协变量，使用 Breslow 方法处理并列事件时间。"),
    ],
    "数据分析" => [
        ("data.missing","缺失值概览","检查各列 null 数量与比例，保留所有行与空列。"),
        ("data.descriptive","多列描述统计","汇总各列分布。缺失值默认报错，可用 missing 选择 drop 整行删除或 mean 按列均值填补。"),
        ("data.scale","特征缩放","同时返回样本标准分数与最小最大归一化值，并标出常数列。"),
        ("data.correlation","相关性分析","在同一批完整观测上计算 Pearson 与 Spearman 相关系数，并列值取平均秩。"),
        ("data.pca","主成分分析","按中心化样本协方差分解，返回载荷、得分与方差贡献率。components 指定保留维数。"),
        ("data.umap","UMAP 降维","按欧氏近邻生成探索性坐标。n_neighbors 为邻居数，n_components 为输出维数，seed 为种子。二维及以上可用 plot 选择 svg 或 png。"),
        ("data.kmeans","K 均值聚类","按原始单位计算欧氏距离。clusters 指定簇数，seed 控制 KMeans++ 初始中心，默认 42。"),
        ("data.hierarchical-clustering","变量层次聚类","按 1 − |Pearson r| 定义列间距离，用平均连接法生成合并树。"),
        ("data.logistic-regression","二项逻辑回归","第一列为预测变量，第二列为 0 或 1 的结局。拒绝分离或未收敛的估计。"),
        ("data.time-series","时间序列摘要","按单列原始行序计算相邻差值与一阶相关，删除缺失行时保留时间间隔。"),
        ("data.chi-square","独立性卡方检验","输入两列分类观测，计算 Pearson 卡方值、自由度、渐近 p 值与期望频数警示。"),
    ],
    "科研图表" => [
        ("figure-style.setup","期刊样式","检查图幅、字号及输出分辨率。"),
        ("figure-style.list-fonts","中文字体清单","列出本机包含“中”和“文”字形的字体。"),
        ("figure-layout.labels","面板编号","生成连续或自定义编号，给已有结构化图表标注并重新排版。"),
        ("figure-profile.profile","图表数据概览","汇总数值范围和缺失情况。"),
        ("figure.workflow","生成科研图表","用结构化序列或 CSV、TSV 内容绘图，并列出从数据概览到导出的各阶段。"),
        ("figure-check.audit","图表检查","复核已有图表文件的格式、尺寸和分辨率，或检查新图的排版。"),
        ("figure-layout.finalize","图表排版","完成轴、标签和图例布局。"),
        ("figure-qa.audit","图表质量复核","检查生成图表中的可读性问题。"),
        ("figure-qa.preview","图表预览","输出位图预览以检查渲染效果。"),
        ("figure-export.export","导出图表","以 SVG 或 PNG 提供图表。"),
    ],
    "引用与写作" => [
        ("standard.citation.ama","AMA 引用","根据指定来源的书目字段生成 AMA 引用。"),
        ("standard.citation.vancouver","Vancouver 引用","根据指定来源的书目字段生成 Vancouver 引用。"),
        ("standard.consort","CONSORT 2010","按随机对照试验报告清单筛查关键词与引文关联。"),
        ("standard.strobe","STROBE 2007","按观察性研究报告清单筛查关键词与引文关联。"),
        ("standard.prisma","PRISMA 2020","按系统综述报告清单筛查关键词与引文关联。"),
        ("standard.stard","STARD 2015","按诊断准确性研究报告清单筛查关键词与引文关联。"),
    ],
}

impl Tool {
    pub fn example(&self) -> Value {
        match self.id {
            "stats.descriptive" => json!({"data":[1,3,6,7]}),
            "stats.ttest" => json!({"group1":[1,2,3],"group2":[4,5,6]}),
            "stats.anova" => json!({"groups":[[1,2,3],[4,5,6],[2,3,4]]}),
            "stats.regression" => json!({"x":[1,2,3],"y":[2,4,7]}),
            "r.survival.km" => json!({"times":[1,2,3,4],"events":[1,0,1,0]}),
            "r.survival.logrank" => {
                json!({"times1":[1,2,3],"events1":[1,1,0],"times2":[2,3,5],"events2":[0,1,1]})
            }
            "r.survival.cox" => {
                json!({"times":[1,1,2,3,3,5,6,7,8,9],"events":[1,1,0,1,1,1,1,0,1,0],
              "covariates":[[1,4,2,3,5,2,1,0,6,3],[0,1,0,1,1,0,1,1,0,0]]})
            }
            "data.missing" => json!({"columns":["x","y"],"rows":[[1,null],[null,2],[4,5]]}),
            "data.umap" => {
                json!({"columns":["a","b","c"],"n_neighbors":15,"n_components":2,"seed":42,
                "rows":[[1,0,1],[2,1,0],[0,2,1],[2,2,1],[1,2,3],[3,1,1],[3,2,1],[2,1,4],[1,3,2],[4,2,2],
                    [6,5,6],[7,6,5],[5,7,6],[7,7,6],[6,7,8],[8,6,6],[8,7,6],[7,6,9],[6,8,7],[9,7,7]]})
            }
            "data.logistic-regression" => {
                json!({"columns":["x","target"],"rows":[[1,0],[2,1],[3,0],[4,1],[5,1]]})
            }
            "data.time-series" => json!({"columns":["x"],"rows":[[1],[2],[4],[7]]}),
            "data.chi-square" => {
                json!({"columns":["group","response"],"rows":[["A","yes"],["A","no"],["B","no"],["B","no"]]})
            }
            id if id.starts_with("data.") => {
                let mut p =
                    json!({"columns":["x","y"],"rows":[[1,1],[2,3],[7,6],[8,9]],"missing":"error"});
                if id == "data.kmeans" {
                    p["clusters"] = json!(2);
                    p["seed"] = json!(42);
                }
                if id == "data.pca" {
                    p["components"] = json!(2);
                }
                p
            }
            "figure-style.setup" => json!({"journal":"nature"}),
            "figure-style.list-fonts" => json!({}),
            "figure-layout.labels" => json!({"count":4}),
            id if id.starts_with("figure") => {
                json!({"kind":"line","series":[{"name":"X","values":[1,2,4]}]})
            }
            "standard.citation.ama" | "standard.citation.vancouver" => {
                json!({"source_id":"p","sources":{"p":{
                "authors":["Jane Doe"],"title":"Example","journal":"Example Journal","year":2024,"volume":"2"}}})
            }
            _ => json!({"text":"方法。研究采用分组设计，报告样本量及研究局限性。"}),
        }
    }
}

pub(super) fn lookup(id: &str) -> Result<(usize, &'static Tool)> {
    TOOLS
        .iter()
        .enumerate()
        .find(|(_, t)| t.id == id)
        .ok_or(UNKNOWN)
}

pub(super) fn entry((i, tool): (usize, &Tool)) -> Value {
    json!({"index":i+1,"id":tool.id,"name":tool.name,"language":"rust",
        "version":env!("CARGO_PKG_VERSION"),"status":"ready","description":tool.description,
        "category":tool.category,"example":tool.example(),"dependencies":[],"dependency_status":"builtin"})
}
