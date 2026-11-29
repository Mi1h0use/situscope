// TCP server that streams bridge messages to connected displays.
//
// All socket work happens on one worker thread. publish() and friends only
// take a mutex and copy a string, so they are safe and cheap to call from
// EuroScope's main thread and can never block it on a slow display.
#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <map>
#include <mutex>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#include "../protocol/messages.h"

namespace situ {

class Server {
public:
    struct Config {
        std::string bindAddress = "127.0.0.1";
        unsigned short port = 0;  // 0 picks a free port, see port()
        std::string token;        // empty: no token required
        std::string helloLine;
        bool acceptCommands = false;  // otherwise commands are refused
    };

    // A command received from a display, with who to answer.
    struct Inbound {
        std::uint64_t client = 0;
        Command command;
    };

    Server() = default;
    ~Server();
    Server(const Server&) = delete;
    Server& operator=(const Server&) = delete;

    // Returns false and fills `error` if the socket cannot be set up.
    bool start(const Config& config, std::string& error);
    void stop();

    unsigned short port() const { return port_; }
    std::size_t clientCount() const { return clientCount_.load(); }

    // Replaces the greeting. Connected displays get the new one followed by
    // a full state dump, as if they had just connected.
    void setHello(const std::string& line);

    // Sends `line` to every display and remembers it under `key` for displays
    // that connect later. With `dedupe`, an unchanged line is not sent again.
    void publish(const std::string& key, const std::string& line, bool dedupe);

    // Forgets every remembered line whose key starts with `keyPrefix`, then
    // sends `line` (the removal notice) if anything was actually forgotten.
    void remove(const std::string& keyPrefix, const std::string& line);

    // Takes the commands received since the last call, oldest first.
    std::vector<Inbound> takeCommands();

    // Sends `line` to one display only, after anything already published.
    void reply(std::uint64_t client, const std::string& line);

private:
    struct Client;
    void run();
    void readLines(Client& client, std::vector<Client*>& newlyGreeted,
                   std::vector<Inbound>& received, std::size_t alreadyQueued);

    Config config_;
    unsigned short port_ = 0;
    std::atomic<bool> running_{false};
    std::atomic<std::size_t> clientCount_{0};
    std::thread worker_;
    std::intptr_t listenSocket_ = -1;

    std::mutex mutex_;
    std::map<std::string, std::string> cache_;  // guarded by mutex_
    std::vector<std::string> pending_;          // guarded by mutex_
    std::string hello_;                         // guarded by mutex_
    bool resync_ = false;                       // guarded by mutex_
    std::vector<Inbound> inbound_;              // guarded by mutex_
    std::vector<std::pair<std::uint64_t, std::string>> replies_;  // guarded by mutex_
};

}  // namespace situ
