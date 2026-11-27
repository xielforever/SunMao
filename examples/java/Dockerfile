FROM maven:3.9-eclipse-temurin-21 AS build
WORKDIR /src
COPY pom.xml Main.java ./
RUN mvn -B -DskipTests package

FROM eclipse-temurin:21-jre
WORKDIR /app
COPY --from=build /src/target/java-sample-1.0.0.jar /app/app.jar
EXPOSE 8080
CMD ["java", "-jar", "/app/app.jar"]
