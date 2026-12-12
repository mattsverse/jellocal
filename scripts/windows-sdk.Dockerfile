FROM scratch AS fetch
COPY cargo-xwin /cargo-xwin
COPY ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
ENV XWIN_CACHE_DIR=/cache XWIN_ARCH=x86_64 XWIN_SDK_VERSION=10.0.26100 XWIN_CRT_VERSION=14.44.17.14
RUN ["/cargo-xwin", "xwin", "cache", "xwin"]

FROM scratch
COPY --from=fetch /cache/xwin/crt /crt
COPY --from=fetch /cache/xwin/sdk /sdk
