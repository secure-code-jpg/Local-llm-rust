// The pinned engine exposes its memory breakdown and layer placement only in C++.
// Borrow the live objects for this call and copy out plain counters only.
#include "measure.h"
#include "llama-ext.h"
#include "llama-model.h"

bool local_measure(const llama_model * model, const llama_context * ctx,
                   ggml_backend_dev_t gpu, local_usage * out) try {
    local_usage usage{};
    const auto count = llama_model_n_layer(model);
    if (count < 1 || count > 256) return false;
    usage.layers = count + 1; // include output, exclude unused NextN layers
    if (gpu) {
        for (int i = 0; i < count; ++i) {
            usage.gpu_layers += model->dev_layer(i) == gpu;
        }
        usage.gpu_layers += model->dev_output() == gpu;
    }

    bool weights = false;
    for (const auto & [type, bytes] : llama_get_memory_breakdown(ctx)) {
        const bool on_gpu = gpu && !ggml_backend_buft_is_host(type)
                            && ggml_backend_buft_get_device(type) == gpu;
        weights |= on_gpu && bytes.model != 0;
        for (auto size : {bytes.model, bytes.context, bytes.compute}) {
            if (size > UINT64_MAX - usage.shared) return false;
            usage.shared += size;
            if (on_gpu) usage.device += size; // subset of shared
        }
    }
    *out = usage;
    return usage.shared != 0 && (!gpu || (weights && usage.gpu_layers != 0));
} catch (...) {
    return false;
}
