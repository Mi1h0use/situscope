#include "server.h"

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <memory>

#include "../protocol/messages.h"

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
using socket_t = SOCKET;
static const socket_t kInvalid = INVALID_SOCKET;
static void closeSocket(socket_t s) { closesocket(s); }
static bool wouldBlock() { return WSAGetLastError() == WSAEWOULDBLOCK; }
static std::string lastError() { return "winsock error " + std::to_string(WSAGetLastError()); }
static void setNonBlocking(socket_t s) {
    u_long on = 1;
    ioctlsocket(s, FIONBIO, &on);
}
#else
#include <arpa/inet.h>
#include <cerrno>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <unistd.h>
using socket_t = int;
static const socket_t kInvalid = -1;
static void closeSocket(socket_t s) { close(s); }
static bool wouldBlock() { return errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR; }
static std::string lastError() { return std::strerror(errno); }
static void setNonBlocking(socket_t s) { fcntl(s, F_SETFL, fcntl(s, F_GETFL, 0) | O_NONBLOCK); }
#endif

namespace situ {
namespace {

using Clock = std::chrono::steady_clock;

// Below FD_SETSIZE on every platform; a controller runs one or two displays.
constexpr std::size_t kMaxClients = 8;
// A display must introduce itself within this time.
constexpr auto kHelloTimeout = std::chrono::seconds(5);
// A display that falls this far behind is dropped rather than buffered forever.
constexpr std::size_t kMaxOutputBuffer = 8u * 1024 * 1024;
constexpr std::size_t kMaxHelloLine = 4096;

bool sameToken(const std::string& a, const std::string& b) {
    // Constant time for equal lengths, so the token cannot be guessed
    // byte by byte from response timing.
    if (a.size() != b.size()) return false;
    unsigned char diff = 0;
    for (std::size_t i = 0; i < a.size(); ++i) diff |= static_cast<unsigned char>(a[i] ^ b[i]);
    return diff == 0;
}

}  // namespace

struct Server::Client {
    socket_t socket = kInvalid;
    bool greeted = false;
    bool closeAfterFlush = false;
    Clock::time_point connected = Clock::now();
    std::string input;
    std::string output;
};

Server::~Server() { stop(); }

bool Server::start(const Config& config, std::string& error) {
    stop();
    config_ = config;

#ifdef _WIN32
    WSADATA wsa;
    if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
        error = "WSAStartup failed";
        return false;
    }
#endif

    sockaddr_in addr{};
    addr.sin_family = AF_INET;
    addr.sin_port = htons(config.port);
    if (inet_pton(AF_INET, config.bindAddress.c_str(), &addr.sin_addr) != 1) {
        error = "invalid bind address " + config.bindAddress;
        return false;
    }

    socket_t s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (s == kInvalid) {
        error = "socket: " + lastError();
        return false;
    }
#ifdef _WIN32
    // Stop another process from binding the same port alongside us.
    BOOL exclusive = TRUE;
    setsockopt(s, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, reinterpret_cast<const char*>(&exclusive),
               sizeof exclusive);
#else
    int reuse = 1;
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &reuse, sizeof reuse);
#endif
    if (bind(s, reinterpret_cast<sockaddr*>(&addr), sizeof addr) != 0 || listen(s, 4) != 0) {
        error = "cannot listen on " + config.bindAddress + ":" + std::to_string(config.port) +
                ": " + lastError();
        closeSocket(s);
        return false;
    }
    sockaddr_in bound{};
    socklen_t len = sizeof bound;
    getsockname(s, reinterpret_cast<sockaddr*>(&bound), &len);
    port_ = ntohs(bound.sin_port);
    setNonBlocking(s);

    {
        std::lock_guard<std::mutex> lock(mutex_);
        hello_ = config.helloLine;
        cache_.clear();
        pending_.clear();
    }
    listenSocket_ = static_cast<std::intptr_t>(s);
    running_ = true;
    worker_ = std::thread([this] { run(); });
    return true;
}

void Server::stop() {
    if (!running_.exchange(false)) return;
    if (worker_.joinable()) worker_.join();
    closeSocket(static_cast<socket_t>(listenSocket_));
    listenSocket_ = -1;
#ifdef _WIN32
    WSACleanup();
#endif
}

void Server::setHello(const std::string& line) {
    std::lock_guard<std::mutex> lock(mutex_);
    if (hello_ == line) return;
    hello_ = line;
    resync_ = true;
}

void Server::publish(const std::string& key, const std::string& line, bool dedupe) {
    std::lock_guard<std::mutex> lock(mutex_);
    std::string& cached = cache_[key];
    if (dedupe && cached == line) return;
    cached = line;
    // Queued even with no display connected: one may be mid-handshake, and
    // the worker discards the queue every few milliseconds anyway.
    pending_.push_back(line);
}

void Server::remove(const std::string& keyPrefix, const std::string& line) {
    std::lock_guard<std::mutex> lock(mutex_);
    bool removed = false;
    auto it = cache_.lower_bound(keyPrefix);
    while (it != cache_.end() && it->first.compare(0, keyPrefix.size(), keyPrefix) == 0) {
        it = cache_.erase(it);
        removed = true;
    }
    if (removed) pending_.push_back(line);
}

void Server::run() {
    const socket_t listener = static_cast<socket_t>(listenSocket_);
    std::vector<std::unique_ptr<Client>> clients;

    while (running_) {
        fd_set readSet, writeSet;
        FD_ZERO(&readSet);
        FD_ZERO(&writeSet);
        FD_SET(listener, &readSet);
        socket_t maxFd = listener;
        for (auto& c : clients) {
            FD_SET(c->socket, &readSet);
            if (!c->output.empty()) FD_SET(c->socket, &writeSet);
            if (c->socket > maxFd) maxFd = c->socket;
        }
        // Short timeout: this is also how often queued messages go out.
        timeval timeout{0, 20 * 1000};
        int ready = select(static_cast<int>(maxFd) + 1, &readSet, &writeSet, nullptr, &timeout);
        if (ready < 0) {
            FD_ZERO(&readSet);
            FD_ZERO(&writeSet);
        }

        if (FD_ISSET(listener, &readSet)) {
            socket_t s = accept(listener, nullptr, nullptr);
            if (s != kInvalid) {
                if (clients.size() >= kMaxClients) {
                    closeSocket(s);
                } else {
                    setNonBlocking(s);
                    int nodelay = 1;
                    setsockopt(s, IPPROTO_TCP, TCP_NODELAY,
                               reinterpret_cast<const char*>(&nodelay), sizeof nodelay);
                    auto c = std::make_unique<Client>();
                    c->socket = s;
                    clients.push_back(std::move(c));
                }
            }
        }

        // Read. Displays only say hello for now; later input is discarded.
        std::vector<Client*> newlyGreeted;
        for (auto& c : clients) {
            if (!FD_ISSET(c->socket, &readSet)) continue;
            char buf[2048];
            auto n = recv(c->socket, buf, sizeof buf, 0);
            if (n == 0 || (n < 0 && !wouldBlock())) {
                c->closeAfterFlush = true;
                c->output.clear();
                continue;
            }
            if (n < 0 || c->greeted || c->closeAfterFlush) continue;
            c->input.append(buf, static_cast<std::size_t>(n));
            auto newline = c->input.find('\n');
            if (newline == std::string::npos) {
                if (c->input.size() > kMaxHelloLine) {
                    c->closeAfterFlush = true;
                }
                continue;
            }
            ClientHello hello;
            std::string refusal;
            if (!parseClientHello(c->input.substr(0, newline), hello)) {
                refusal = "expected a hello message";
            } else if (hello.protocol != kProtocolVersion) {
                refusal = "unsupported protocol version " + std::to_string(hello.protocol) +
                          ", this bridge speaks " + std::to_string(kProtocolVersion);
            } else if (!config_.token.empty() && !sameToken(hello.token, config_.token)) {
                refusal = "invalid token";
            }
            c->input.clear();
            if (refusal.empty()) {
                newlyGreeted.push_back(c.get());
            } else {
                c->output = errorLine(refusal) + "\n";
                c->closeAfterFlush = true;
            }
        }

        // Take the queue and, in the same critical section, the state dump for
        // displays that just said hello. The dump already reflects everything
        // in the queue, so those displays must not get the queue as well.
        std::vector<std::string> queue;
        std::string dump;
        bool resync = false;
        {
            std::lock_guard<std::mutex> lock(mutex_);
            queue.swap(pending_);
            resync = resync_;
            resync_ = false;
            if (!newlyGreeted.empty() || resync) {
                dump = hello_ + "\n";
                for (auto& entry : cache_) {
                    dump += entry.second;
                    dump += '\n';
                }
                dump += syncedLine() + "\n";
            }
        }
        for (auto& c : clients) {
            if (!c->greeted || c->closeAfterFlush) continue;
            if (resync) {
                c->output += dump;
            } else {
                for (auto& line : queue) {
                    c->output += line;
                    c->output += '\n';
                }
            }
            if (c->output.size() > kMaxOutputBuffer) {
                c->output.clear();
                c->closeAfterFlush = true;
            }
        }
        for (Client* c : newlyGreeted) {
            c->output = dump;
            c->greeted = true;
        }

        // Write whatever each socket will take right now.
        for (auto& c : clients) {
            while (!c->output.empty()) {
#ifdef MSG_NOSIGNAL
                const int flags = MSG_NOSIGNAL;
#else
                const int flags = 0;
#endif
                auto n = send(c->socket, c->output.data(),
                              static_cast<int>(std::min<std::size_t>(c->output.size(), 65536)),
                              flags);
                if (n > 0) {
                    c->output.erase(0, static_cast<std::size_t>(n));
                } else {
                    if (!wouldBlock()) {
                        c->output.clear();
                        c->closeAfterFlush = true;
                    }
                    break;
                }
            }
        }

        const auto now = Clock::now();
        std::size_t greeted = 0;
        for (auto it = clients.begin(); it != clients.end();) {
            Client& c = **it;
            bool drop = (c.closeAfterFlush && c.output.empty()) ||
                        (!c.greeted && !c.closeAfterFlush && now - c.connected > kHelloTimeout);
            if (drop) {
                closeSocket(c.socket);
                it = clients.erase(it);
            } else {
                if (c.greeted) ++greeted;
                ++it;
            }
        }
        clientCount_ = greeted;
    }

    for (auto& c : clients) closeSocket(c->socket);
}

}  // namespace situ
