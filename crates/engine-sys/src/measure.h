#pragma once
#include "llama.h"

struct local_usage {
    uint64_t shared;
    uint64_t device;
    uint32_t layers;
    uint32_t gpu_layers;
};

#ifdef __cplusplus
extern "C"
#endif
bool local_measure(const struct llama_model * model, const struct llama_context * ctx,
                   ggml_backend_dev_t gpu, struct local_usage * out);
