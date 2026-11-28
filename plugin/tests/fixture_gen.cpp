// Prints sample messages, one per line. The output is committed as
// tests/fixtures/bridge_messages.ndjson and parsed by the Rust tests, which
// keeps the C++ writer and the Rust reader in agreement.
#include <cstdio>

#include "sample_messages.h"

int main() {
    for (const auto& sample : situ::sampleMessages()) {
        std::fputs(sample.line.c_str(), stdout);
        std::fputc('\n', stdout);
    }
    return 0;
}
