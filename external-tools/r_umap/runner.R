#!/usr/bin/env Rscript
# R UMAP dimensionality reduction workspace tool

args <- commandArgs(trailingOnly = TRUE)

tool_kind <- "umap"
input_path <- NULL
output_path <- NULL
check_deps <- FALSE
n_components <- 2L
n_neighbors <- 15L
seed <- 42L

i <- 1
while (i <= length(args)) {
  if (args[i] == "--tool-kind" && i + 1 <= length(args)) {
    tool_kind <- args[i + 1]
    i <- i + 2
  } else if (args[i] == "--input" && i + 1 <= length(args)) {
    input_path <- args[i + 1]
    i <- i + 2
  } else if (args[i] == "--output" && i + 1 <= length(args)) {
    output_path <- args[i + 1]
    i <- i + 2
  } else if (args[i] == "--check-deps") {
    check_deps <- TRUE
    i <- i + 1
  } else if (args[i] == "--seed" && i + 1 <= length(args)) {
    if (!grepl("^[0-9]+$", args[i + 1])) stop("expected an integer seed")
    seed <- as.integer(args[i + 1])
    i <- i + 2
  } else if (args[i] == "--n-components" && i + 1 <= length(args)) {
    if (!grepl("^[0-9]+$", args[i + 1])) stop("expected an integer dimension")
    n_components <- as.integer(args[i + 1])
    i <- i + 2
  } else if (args[i] == "--n-neighbors" && i + 1 <= length(args)) {
    if (!grepl("^[0-9]+$", args[i + 1])) stop("expected an integer neighbor count")
    n_neighbors <- as.integer(args[i + 1])
    i <- i + 2
  } else {
    stop("unrecognized or incomplete argument")
  }
}

if (tool_kind != "umap") stop("expected tool-kind umap")
if (!is.null(output_path) && !tolower(tools::file_ext(output_path)) %in% c("json", "png", "jpg", "svg")) {
  stop("expected a JSON, PNG, JPG or SVG output")
}
apis <- list(
  jsonlite = "toJSON", ggplot2 = c("ggplot", "aes", "geom_point", "theme_minimal", "ggtitle"),
  readr = c("read_delim", "problems"), umap = c("umap", "umap.defaults")
)
required <- names(apis)
# All names are constants. Diagnostics must work even without jsonlite.
report <- function(status, packages) {
  cat('{"status":"', status, '","packages":[', paste(sprintf('"%s"', packages), collapse = ","), ']}\n', sep = "")
  quit(status = 2)
}
missing <- required[!vapply(required, function(pkg) length(find.package(pkg, quiet = TRUE)) > 0L, logical(1))]
if (length(missing)) report("missing", missing)
unusable <- required[!vapply(required, function(pkg) {
  requireNamespace(pkg, quietly = TRUE) && all(apis[[pkg]] %in% getNamespaceExports(pkg))
}, logical(1))]
if (length(unusable)) report("unusable", unusable)
if (check_deps) {
  cat(jsonlite::toJSON(list(status = "ok", packages = required), auto_unbox = TRUE), "\n")
  quit(status = 0)
}

suppressPackageStartupMessages({
  library(ggplot2)
  library(readr)
  library(umap)
})

demo <- is.null(input_path)
if (!demo) {
  if (!file.exists(input_path)) stop("input file not found")
  if (!is.null(output_path) && normalizePath(input_path) == normalizePath(output_path, mustWork = FALSE)) {
    stop("output would replace the input")
  }
  df <- read_delim(input_path, delim = ifelse(grepl("\\.(tsv|tab)$", input_path, ignore.case = TRUE), "\t", ","),
                   show_col_types = FALSE, name_repair = "check_unique", num_threads = 1L)
  if (nrow(problems(df))) stop("malformed input table")
} else {
  set.seed(42)
  df <- as.data.frame(matrix(rnorm(100), nrow = 20, ncol = 5))
  colnames(df) <- paste0("feature_", seq_len(ncol(df)))
  rownames(df) <- paste0("sample_", seq_len(nrow(df)))
}

numeric_cols <- vapply(df, is.numeric, logical(1))
mat <- as.matrix(df[, numeric_cols, drop = FALSE])
if (!ncol(mat) || !nrow(mat) || any(!is.finite(mat))) stop("expected a complete finite numeric matrix")
if (!is.null(output_path)) dir.create(dirname(output_path), recursive = TRUE, showWarnings = FALSE)

if (anyNA(c(seed, n_neighbors, n_components)) || seed < 0L ||
    n_neighbors < 2L || n_neighbors >= nrow(mat) ||
    n_components < 1L || n_components >= nrow(mat) - 1L) {
  stop("invalid seed, neighbor count or embedding dimension")
}
image <- !is.null(output_path) && grepl("\\.(png|jpg|svg)$", output_path, ignore.case = TRUE)
if (image && n_components < 2L) stop("a scatter plot requires at least two dimensions")
set.seed(seed)
umap_config <- umap.defaults
umap_config$n_components <- n_components
umap_config$n_neighbors <- n_neighbors

umap_result <- umap(mat, config = umap_config)
embedding <- umap_result$layout
if (!is.matrix(embedding) || !identical(dim(embedding), c(nrow(mat), n_components)) ||
    any(!is.finite(embedding))) stop("unexpected UMAP dimensions or coordinates")
colnames(embedding) <- paste0("UMAP", seq_len(ncol(embedding)))
rownames(embedding) <- rownames(mat)

if (!is.null(output_path)) {
  if (image) {
    switch(tolower(tools::file_ext(output_path)),
      png = png(output_path, width = 800, height = 600, res = 150),
      jpg = jpeg(output_path, width = 800, height = 600, res = 150),
      svg = svg(output_path, width = 8, height = 6)
    )
    plot_df <- as.data.frame(embedding)
    p <- ggplot(plot_df, aes(x = UMAP1, y = UMAP2)) +
      geom_point(size = 3, alpha = 0.7) +
      theme_minimal() +
      ggtitle(if (demo) "UMAP Projection (demo)" else "UMAP Projection")
    print(p)
    invisible(dev.off())
  } else {
    writeLines(jsonlite::toJSON(as.data.frame(embedding), pretty = TRUE, digits = NA), output_path)
  }
  cat(jsonlite::toJSON(list(status = "ok", demo = demo, seed = seed, n_neighbors = n_neighbors, output = output_path, shape = dim(embedding)), auto_unbox = TRUE), "\n")
} else {
  cat(jsonlite::toJSON(list(
    status = "ok", demo = demo, seed = seed, n_neighbors = n_neighbors,
    shape = dim(embedding),
    message = "UMAP embedding computed. Use --output to save."
  ), auto_unbox = TRUE), "\n")
}
