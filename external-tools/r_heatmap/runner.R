#!/usr/bin/env Rscript
# R heatmap visualization workspace tool

args <- commandArgs(trailingOnly = TRUE)

tool_kind <- "heatmap"
input_path <- NULL
output_path <- NULL
check_deps <- FALSE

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
  } else {
    stop("unrecognized or incomplete argument")
  }
}

if (tool_kind != "heatmap") stop("expected tool-kind heatmap")
if (!is.null(output_path) && tolower(tools::file_ext(output_path)) != "png") stop("expected a PNG output")
apis <- list(
  jsonlite = "toJSON",
  readr = c("read_delim", "problems"), pheatmap = "pheatmap"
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
  library(readr)
  library(pheatmap)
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
  df <- data.frame(
    gene_a = c(1.2, 3.4, 2.1, 4.5, 0.8),
    gene_b = c(2.3, 1.1, 4.2, 0.9, 3.6),
    gene_c = c(3.1, 2.8, 1.5, 3.2, 2.0),
    gene_d = c(0.5, 4.1, 2.9, 1.3, 3.8),
    row.names = paste0("sample_", 1:5)
  )
}

numeric_cols <- vapply(df, is.numeric, logical(1))
mat <- as.matrix(df[, numeric_cols, drop = FALSE])
if (!ncol(mat) || !nrow(mat) || any(!is.finite(mat))) stop("expected a complete finite numeric matrix")
if (!is.null(output_path)) dir.create(dirname(output_path), recursive = TRUE, showWarnings = FALSE)

if (!is.null(output_path)) {
  png(output_path, width = 800, height = 600, res = 150)
  pheatmap(mat, main = if (demo) "Heatmap (demo)" else "Heatmap", cluster_rows = nrow(mat) > 1L, cluster_cols = ncol(mat) > 1L)
  invisible(dev.off())
  cat(jsonlite::toJSON(list(status = "ok", demo = demo, output = output_path, shape = dim(mat)), auto_unbox = TRUE), "\n")
} else {
  cat(jsonlite::toJSON(list(
    status = "ok", demo = demo,
    shape = dim(mat),
    columns = colnames(mat),
    message = "Matrix checked. Use --output to render a PNG."
  ), auto_unbox = TRUE), "\n")
}
